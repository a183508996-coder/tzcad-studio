using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;

namespace TzCadViewer.Dxf
{
    /// <summary>
    /// ASCII DXF 解析器（R12-R2018）。
    /// 支持普通实体和部分公开代理图形指令；天正私有数据不会自动变成普通实体。
    /// 空代理与未支持实体会写入兼容性清单。
    /// </summary>
    public class DxfParser
    {
        private readonly CadDocument _doc = new CadDocument();
        private List<GroupCode> _codes;
        private int _pos;

        private struct GroupCode
        {
            public int Code;
            public string Value;
            public GroupCode(int code, string value) { Code = code; Value = value; }
        }

        public static CadDocument Parse(string dxfPath)
        {
            var parser = new DxfParser();
            return parser.ParseInternal(dxfPath);
        }

        public static CadDocument ParseText(string dxfText)
        {
            var parser = new DxfParser();
            parser._codes = Tokenize(dxfText);
            return parser.ParseCodes();
        }

        private CadDocument ParseInternal(string path)
        {
            // DXF 可能是 UTF-8 / ANSI(GBK) / UTF-16，逐个尝试
            string text = ReadDxfText(path);
            _codes = Tokenize(text);
            return ParseCodes();
        }

        private static string ReadDxfText(string path)
        {
            var bytes = File.ReadAllBytes(path);
            // UTF-16 BOM
            if (bytes.Length >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE)
                return Encoding.Unicode.GetString(bytes, 2, bytes.Length - 2);
            if (bytes.Length >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF)
                return Encoding.BigEndianUnicode.GetString(bytes, 2, bytes.Length - 2);
            if (bytes.Length >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF)
                return new UTF8Encoding(false).GetString(bytes, 3, bytes.Length - 3);

            // 先按 UTF-8 严格解码，失败按 GBK（中文图纸常见 ANSI/GBK）
            try
            {
                return new UTF8Encoding(false, true).GetString(bytes);
            }
            catch
            {
                Encoding gbk;
                try { gbk = Encoding.GetEncoding("GBK"); }
                catch { gbk = Encoding.Default; }
                return gbk.GetString(bytes);
            }
        }

        private static List<GroupCode> Tokenize(string text)
        {
            var result = new List<GroupCode>();
            // DXF 是严格的 组码行 + 值行 交替结构；用按行读取比 Regex 更稳
            using (var sr = new StringReader(text))
            {
                string codeLine;
                while ((codeLine = sr.ReadLine()) != null)
                {
                    string valueLine = sr.ReadLine() ?? "";
                    int code;
                    if (!int.TryParse(codeLine.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out code))
                        continue;
                    result.Add(new GroupCode(code, valueLine.TrimEnd('\r')));
                }
            }
            return result;
        }

        private CadDocument ParseCodes()
        {
            _pos = 0;
            string currentSection = "";

            while (_pos < _codes.Count - 1)
            {
                int code = _codes[_pos].Code;
                string val = _codes[_pos].Value;

                // 每个 SECTION 以 0/SECTION 开始，紧随 2/<sectionName>
                if (code == 0 && val.Equals("SECTION", StringComparison.OrdinalIgnoreCase))
                {
                    if (_pos + 1 < _codes.Count && _codes[_pos + 1].Code == 2)
                    {
                        currentSection = _codes[_pos + 1].Value;
                        _pos += 2;
                        ParseSection(currentSection);
                        currentSection = "";
                        continue;
                    }
                }
                // HEADER 里的 $ACADVER 等也可能裸露，简单跳过 EOF
                if (code == 0 && val.Equals("EOF", StringComparison.OrdinalIgnoreCase))
                    break;

                _pos++;
            }

            _doc.RecalcExtents();
            return _doc;
        }

        private void ParseSection(string section)
        {
            switch (section.ToUpperInvariant())
            {
                case "HEADER": ParseHeader(); break;
                case "TABLES": ParseTables(); break;
                case "BLOCKS": ParseBlocks(); break;
                case "ENTITIES": ParseEntities(insertToDoc: true); break;
                default: SkipSection(); break;
            }
        }

        private void SkipSection()
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                { _pos++; return; }
                _pos++;
            }
        }

        private void ParseHeader()
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                { _pos++; return; }
                if (_codes[_pos].Code == 9 && _codes[_pos].Value == "$ACADVER")
                {
                    if (_pos + 1 < _codes.Count) _doc.DwgVersion = _codes[_pos + 1].Value;
                }
                _pos++;
            }
        }

        /// <summary>解析 TABLES 段，目前只要 LAYER 表和 LTYPE(用于虚线)，其余跳过。</summary>
        private void ParseTables()
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                { _pos++; return; }

                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("TABLE", StringComparison.OrdinalIgnoreCase))
                {
                    string tableName = _pos + 1 < _codes.Count && _codes[_pos + 1].Code == 2
                        ? _codes[_pos + 1].Value.ToUpperInvariant() : "";
                    _pos += 2;
                    if (tableName == "LAYER") ParseLayerTable();
                    else SkipTable();
                    continue;
                }
                _pos++;
            }
        }

        private void SkipTable()
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 &&
                    (_codes[_pos].Value.Equals("ENDTAB", StringComparison.OrdinalIgnoreCase) ||
                     _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase)))
                { _pos++; return; }
                _pos++;
            }
        }

        private void ParseLayerTable()
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0)
                {
                    string v = _codes[_pos].Value;
                    if (v.Equals("ENDTAB", StringComparison.OrdinalIgnoreCase) ||
                        v.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                    { _pos++; return; }
                    if (v.Equals("LAYER", StringComparison.OrdinalIgnoreCase))
                    {
                        _pos++;
                        ParseOneLayer();
                        continue;
                    }
                }
                _pos++;
            }
        }

        private void ParseOneLayer()
        {
            var lay = new LayerInfo();
            while (_pos < _codes.Count && !(_codes[_pos].Code == 0))
            {
                int c = _codes[_pos].Code;
                string v = _codes[_pos].Value;
                switch (c)
                {
                    case 2: lay.Name = v; break;
                    case 62:
                        int ci = ToInt(v);
                        lay.IsOff = ci < 0;            // 负颜色值=关闭
                        lay.ColorIndex = Math.Abs(ci);
                        break;
                    case 70:
                        int flags = ToInt(v);
                        lay.IsFrozen = (flags & 1) != 0;
                        lay.IsLocked = (flags & 4) != 0;
                        break;
                    // 290 is the plotting flag, not layer visibility.
                    case 420: lay.TrueColor = ToInt(v); break;
                    case 6: lay.LineType = v; break;
                }
                _pos++;
            }
            if (!string.IsNullOrEmpty(lay.Name) && !_doc.Layers.ContainsKey(lay.Name))
                _doc.Layers[lay.Name] = lay;
        }

        private void ParseBlocks()
        {
            string currentBlockName = null;
            var currentEntities = new List<CadEntity>();

            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                {
                    if (currentBlockName != null && currentEntities.Count > 0)
                        _doc.Blocks[currentBlockName] = currentEntities;
                    _pos++;
                    return;
                }

                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("BLOCK", StringComparison.OrdinalIgnoreCase))
                {
                    // 保存上一个块
                    if (currentBlockName != null && currentEntities.Count > 0)
                        _doc.Blocks[currentBlockName] = currentEntities;

                    currentBlockName = null;
                    currentEntities = new List<CadEntity>();
                    _pos++;
                    while (_pos < _codes.Count && _codes[_pos].Code != 0)
                    {
                        if (_codes[_pos].Code == 2) currentBlockName = _codes[_pos].Value;
                        _pos++;
                    }
                    continue;
                }

                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDBLK", StringComparison.OrdinalIgnoreCase))
                {
                    if (currentBlockName != null && currentEntities.Count > 0)
                    {
                        _doc.Blocks[currentBlockName] = currentEntities;
                        currentEntities = new List<CadEntity>();
                    }
                    _pos++;
                    while (_pos < _codes.Count && _codes[_pos].Code != 0) _pos++;
                    continue;
                }

                // 块内的实体
                if (_codes[_pos].Code == 0 && IsEntityType(_codes[_pos].Value))
                {
                    var ent = ParseEntity(out _);
                    if (ent != null) currentEntities.Add(ent);
                    continue;
                }
                _pos++;
            }
        }

        private void ParseEntities(bool insertToDoc)
        {
            while (_pos < _codes.Count - 1)
            {
                if (_codes[_pos].Code == 0 && _codes[_pos].Value.Equals("ENDSEC", StringComparison.OrdinalIgnoreCase))
                { _pos++; return; }

                if (_codes[_pos].Code == 0 && IsEntityType(_codes[_pos].Value))
                {
                    var ent = ParseEntity(out bool isProxy);
                    if (ent != null && insertToDoc)
                    {
                        _doc.Entities.Add(ent);
                        if (isProxy) _doc.ProxyEntityCount++;
                    }
                    continue;
                }
                _pos++;
            }
        }

        private static bool IsEntityType(string v)
        {
            switch (v.ToUpperInvariant())
            {
                case "LINE": case "LWPOLYLINE": case "POLYLINE":
                case "CIRCLE": case "ARC": case "ELLIPSE": case "POINT":
                case "TEXT": case "ATTRIB": case "MTEXT": case "INSERT": case "ACAD_TABLE": case "SOLID": case "3DFACE":
                case "HATCH": case "SPLINE": case "DIMENSION":
                case "PROXY_ENTITY": case "ACAD_PROXY_ENTITY":
                    return true;
                default: return !v.Equals("SEQEND", StringComparison.OrdinalIgnoreCase) && !v.Equals("VERTEX", StringComparison.OrdinalIgnoreCase);
            }
        }

        /// <summary>解析单个实体。返回实体，isProxy 标识是否天正/自定义代理对象。</summary>
        private CadEntity ParseEntity(out bool isProxy)
        {
            isProxy = false;
            string type = _codes[_pos].Value.ToUpperInvariant();
            _pos++; // 跳过 0/<type>

            // 收集该实体的所有组码，直到下一个 0 组码
            var groups = new List<GroupCode>();
            while (_pos < _codes.Count && _codes[_pos].Code != 0)
            {
                groups.Add(_codes[_pos]);
                _pos++;
            }

            if (type == "PROXY_ENTITY" || type == "ACAD_PROXY_ENTITY") isProxy = true;

            try
            {
                switch (type)
                {
                    case "LINE": return ParseLine(groups, isProxy);
                    case "LWPOLYLINE": return ParseLwPolyline(groups, isProxy);
                    case "POLYLINE": return ParsePolylineFull(groups, isProxy);
                    case "CIRCLE": return ParseCircle(groups, isProxy);
                    case "ARC": return ParseArc(groups, isProxy);
                    case "ELLIPSE": return ParseEllipse(groups, isProxy);
                    case "POINT": return ParsePoint(groups, isProxy);
                    case "TEXT": case "ATTRIB": return ParseText(groups, isProxy);
                    case "MTEXT": return ParseMText(groups, isProxy);
                    case "INSERT": return ParseInsert(groups, isProxy);
                    case "ACAD_TABLE":
                        _doc.RecoveredTables++;
                        return ParseInsert(groups, isProxy);
                    case "SOLID": case "3DFACE": return ParseSolid(groups, isProxy);
                    case "HATCH": return ParseHatch(groups, isProxy);
                    case "SPLINE": return ParseSpline(groups, isProxy);
                    case "DIMENSION":
                        string dimensionBlock = groups.FirstOrDefault(c => c.Code == 2).Value;
                        if (!string.IsNullOrEmpty(dimensionBlock) && _doc.Blocks.ContainsKey(dimensionBlock))
                            return FillCommon(new InsertEntity { BlockName = dimensionBlock }, groups, isProxy);
                        return ParseDimension(groups, isProxy);
                    default:
                        var unk = FillCommon(new UnknownEntity { DxfType = type }, groups, isProxy);
                        int at = groups.FindIndex(g => g.Code == 100 && g.Value == "AcDbProxyEntity");
                        at = groups.FindIndex(Math.Max(0, at), g => g.Code == 92 || g.Code == 160);
                        if (at >= 0)
                        {
                            int size = ToInt(groups[at].Value);
                            var hex = new StringBuilder();
                            for (int j = at + 1; j < groups.Count && groups[j].Code == 310; j++) hex.Append(groups[j].Value.Trim());
                            if (hex.Length > 0 && hex.Length <= 32 * 1024 * 1024)
                            {
                                var bytes = Convert.FromHexString(hex.ToString());
                                unk.Graphics = ProxyGraphics.Decode(bytes[..Math.Min(Math.Max(0, size), bytes.Length)], _doc.Issues, unk.Handle, unk.Layer);
                            }
                        }
                        if (unk.Graphics.Count == 0) _doc.Issues.Add(new("缺失", type, unk.Handle, unk.Layer, "未支持的实体或空代理图形。"));
                        return unk;
                }
            }
            catch (Exception ex)
            {
                _doc.Issues.Add(new("缺失", type, groups.FirstOrDefault(c => c.Code == 5).Value ?? "", groups.FirstOrDefault(c => c.Code == 8).Value ?? "0", "实体解析失败：" + ex.Message));
                return null; // 坏实体跳过，不影响整体
            }
        }

        private static T FillCommon<T>(T e, List<GroupCode> g, bool isProxy) where T : CadEntity
        {
            int colorIndexSeen = 256;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 8: e.Layer = c.Value; break;
                    case 5: e.Handle = c.Value; break;
                    case 62: colorIndexSeen = ToInt(c.Value); break;
                    case 420: e.TrueColor = ToInt(c.Value); break;
                    case 370: e.LineWeight = Math.Abs(ToDouble(c.Value)) / 100.0; break; // 1/100 mm
                    case 6: e.LineTypeName = c.Value; break;
                    case 41: e.LineTypeScale = ToDouble(c.Value); break;
                }
            }
            e.ColorIndex = Math.Abs(colorIndexSeen);
            e.Invisible = colorIndexSeen < 0 || g.Any(c => c.Code == 60 && ToInt(c.Value) != 0);
            e.IsProxy = isProxy;
            return e;
        }

        private static LineEntity ParseLine(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new LineEntity(), g, proxy);
            double x1 = 0, y1 = 0, x2 = 0, y2 = 0;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: x1 = ToDouble(c.Value); break;
                    case 20: y1 = ToDouble(c.Value); break;
                    case 11: x2 = ToDouble(c.Value); break;
                    case 21: y2 = ToDouble(c.Value); break;
                }
            }
            e.Start = new Pt2(x1, y1); e.End = new Pt2(x2, y2);
            return e;
        }

        private static PolylineEntity ParseLwPolyline(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new PolylineEntity(), g, proxy);
            double x = 0, y = 0;
            bool hasX = false;
            // LWPOLYLINE: 10/20 成对出现，42=该点之后的凸度，70=标志位(1=闭合)
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10:
                        if (hasX) e.Points.Add(new Pt2(x, y)); // 上一个点入库
                        x = ToDouble(c.Value); hasX = true; y = 0;
                        break;
                    case 20: y = ToDouble(c.Value); break;
                    case 42: e.HasBulges = true; e.Bulges.Add(ToDouble(c.Value)); break;
                    case 70: e.Closed = (ToInt(c.Value) & 1) != 0; break;
                }
            }
            if (hasX) e.Points.Add(new Pt2(x, y));
            return e;
        }

        /// <summary>
        /// 老式 POLYLINE：顶点在后续 VERTEX 实体里，以 SEQEND 结束。
        /// 这里主动吞掉这些跟随实体并合并顶点，避免主循环把 VERTEX 当成空实体绘制。
        /// </summary>
        private PolylineEntity ParsePolylineFull(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new PolylineEntity(), g, proxy);
            foreach (var c in g)
            {
                if (c.Code == 70) e.Closed = (ToInt(c.Value) & 1) != 0;
                if (c.Code == 71) e.HasBulges = e.HasBulges || ToInt(c.Value) != 0; // 顶点含凸度
            }

            // 向后扫描 VERTEX ... SEQEND
            while (_pos < _codes.Count && _codes[_pos].Code == 0 &&
                   _codes[_pos].Value.Equals("VERTEX", StringComparison.OrdinalIgnoreCase))
            {
                _pos++; // 跳过 0/VERTEX
                double x = 0, y = 0;
                double bulge = 0;
                bool hasB = false;
                while (_pos < _codes.Count && _codes[_pos].Code != 0)
                {
                    var c = _codes[_pos];
                    if (c.Code == 10) x = ToDouble(c.Value);
                    else if (c.Code == 20) y = ToDouble(c.Value);
                    else if (c.Code == 42) { bulge = ToDouble(c.Value); hasB = true; }
                    _pos++;
                }
                e.Points.Add(new Pt2(x, y));
                if (hasB) { e.HasBulges = true; e.Bulges.Add(bulge); }
            }

            // 吞掉 SEQEND
            if (_pos < _codes.Count && _codes[_pos].Code == 0 &&
                _codes[_pos].Value.Equals("SEQEND", StringComparison.OrdinalIgnoreCase))
            {
                _pos++;
                while (_pos < _codes.Count && _codes[_pos].Code != 0) _pos++;
            }
            return e;
        }

        private static CircleEntity ParseCircle(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new CircleEntity(), g, proxy);
            double x = 0, y = 0, r = 0;
            foreach (var c in g)
            {
                switch (c.Code) { case 10: x = ToDouble(c.Value); break; case 20: y = ToDouble(c.Value); break; case 40: r = ToDouble(c.Value); break; }
            }
            e.Center = new Pt2(x, y); e.Radius = Math.Abs(r);
            return e;
        }

        private static ArcEntity ParseArc(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new ArcEntity(), g, proxy);
            double x = 0, y = 0, r = 0, sa = 0, ea = 0;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: x = ToDouble(c.Value); break;
                    case 20: y = ToDouble(c.Value); break;
                    case 40: r = ToDouble(c.Value); break;
                    case 50: sa = ToDouble(c.Value); break;
                    case 51: ea = ToDouble(c.Value); break;
                }
            }
            e.Center = new Pt2(x, y); e.Radius = Math.Abs(r);
            e.StartAngle = sa; e.EndAngle = ea;
            return e;
        }

        private static EllipseEntity ParseEllipse(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new EllipseEntity(), g, proxy);
            double cx = 0, cy = 0, mx = 0, my = 0, ratio = 1, sp = 0, ep = Math.PI * 2;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: cx = ToDouble(c.Value); break;
                    case 20: cy = ToDouble(c.Value); break;
                    case 11: mx = ToDouble(c.Value); break;
                    case 21: my = ToDouble(c.Value); break;
                    case 40: ratio = ToDouble(c.Value); break;
                    case 41: sp = ToDouble(c.Value); break;
                    case 42: ep = ToDouble(c.Value); break;
                }
            }
            e.Center = new Pt2(cx, cy); e.MajorAxis = new Pt2(mx, my);
            e.Ratio = ratio; e.StartParam = sp; e.EndParam = ep;
            return e;
        }

        private static PointEntity ParsePoint(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new PointEntity(), g, proxy);
            double x = 0, y = 0;
            foreach (var c in g) { if (c.Code == 10) x = ToDouble(c.Value); if (c.Code == 20) y = ToDouble(c.Value); }
            e.Location = new Pt2(x, y);
            return e;
        }

        private static TextEntity ParseText(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new TextEntity(), g, proxy);
            double x = 0, y = 0, h = 2.5, rot = 0;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: x = ToDouble(c.Value); break;
                    case 20: y = ToDouble(c.Value); break;
                    case 11: e.AlignPoint = new Pt2(ToDouble(c.Value), e.AlignPoint.Y); e.HasAlignPoint = true; break;
                    case 21: e.AlignPoint = new Pt2(e.AlignPoint.X, ToDouble(c.Value)); e.HasAlignPoint = true; break;
                    case 40: h = ToDouble(c.Value); break;
                    case 50: rot = ToDouble(c.Value); break;
                    case 72: e.HorizontalAlign = ToInt(c.Value); break;
                    case 73: e.VerticalAlign = ToInt(c.Value); break;
                    case 7: e.StyleName = c.Value; break;
                    case 1: e.Value = c.Value; break;
                    case 3: e.Value += c.Value; break; // 长文本续行
                }
            }
            e.Position = new Pt2(x, y); e.Height = Math.Abs(h); e.Rotation = rot;
            return e;
        }

        private static MTextEntity ParseMText(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new MTextEntity(), g, proxy);
            double x = 0, y = 0, h = 2.5, rot = 0, w = 0;
            var sb = new StringBuilder();
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: x = ToDouble(c.Value); break;
                    case 20: y = ToDouble(c.Value); break;
                    case 40: h = ToDouble(c.Value); break;
                    case 41: w = ToDouble(c.Value); break;
                    case 50: rot = ToDouble(c.Value); break;
                    case 71: e.Attachment = ToInt(c.Value); break;
                    case 1: sb.Append(c.Value); break;
                    case 3: sb.Append(c.Value); break;
                }
            }
            e.Position = new Pt2(x, y); e.Height = Math.Abs(h); e.Rotation = rot;
            e.Width = w; e.Value = CleanMText(sb.ToString());
            return e;
        }

        /// <summary>去掉 MText 的格式控制码，如 \P 换行、\fSimSun|b0|i0; 等。</summary>
        private static string CleanMText(string s)
        {
            if (string.IsNullOrEmpty(s)) return "";
            var sb = new StringBuilder();
            for (int i = 0; i < s.Length; i++)
            {
                if (s[i] == '\\' && i + 1 < s.Length)
                {
                    char n = s[i + 1];
                    if (n == 'P') { sb.Append('\n'); i++; continue; }
                    if (n == 'f') { while (i < s.Length && s[i] != ';') i++; continue; }
                    if (n == 'F' || n == 'H' || n == 'h' || n == 'W' || n == 'Q' || n == 'A' || n == 'T')
                    { while (i < s.Length && s[i] != ';') i++; continue; }
                    if (n == '\\') { sb.Append('\\'); i++; continue; }
                    i++; continue;
                }
                sb.Append(s[i]);
            }
            return sb.ToString();
        }

        private static InsertEntity ParseInsert(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new InsertEntity(), g, proxy);
            double x = 0, y = 0, rot = 0;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 2: e.BlockName = c.Value; break;
                    case 10: x = ToDouble(c.Value); break;
                    case 20: y = ToDouble(c.Value); break;
                    case 41: e.XScale = ToDouble(c.Value); break;
                    case 42: e.YScale = ToDouble(c.Value); break;
                    case 43: e.ZScale = ToDouble(c.Value); break;
                    case 50: rot = ToDouble(c.Value); break;
                    case 70: e.ColumnCount = Math.Max(1, ToInt(c.Value)); break;
                    case 71: e.RowCount = Math.Max(1, ToInt(c.Value)); break;
                    case 44: e.ColumnSpacing = ToDouble(c.Value); break;
                    case 45: e.RowSpacing = ToDouble(c.Value); break;
                }
            }
            e.Position = new Pt2(x, y); e.Rotation = rot;
            return e;
        }

        private static SolidEntity ParseSolid(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new SolidEntity(), g, proxy);
            double[] x = new double[4], y = new double[4];
            int idx = -1;
            foreach (var c in g)
            {
                if (c.Code == 10) { idx++; x[idx >= 0 && idx < 4 ? idx : 3] = ToDouble(c.Value); }
                else if (c.Code == 20 && idx >= 0 && idx < 4) y[idx] = ToDouble(c.Value);
                else if (c.Code == 11) { x[1] = ToDouble(c.Value); }
                else if (c.Code == 21) y[1] = ToDouble(c.Value);
                else if (c.Code == 12) x[2] = ToDouble(c.Value);
                else if (c.Code == 22) y[2] = ToDouble(c.Value);
                else if (c.Code == 13) x[3] = ToDouble(c.Value);
                else if (c.Code == 23) y[3] = ToDouble(c.Value);
            }
            e.P1 = new Pt2(x[0], y[0]); e.P2 = new Pt2(x[1], y[1]);
            e.P3 = new Pt2(x[2], y[2]); e.P4 = new Pt2(x[3], y[3]);
            return e;
        }

        private static HatchEntity ParseHatch(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new HatchEntity(), g, proxy);
            foreach (var c in g)
            {
                if (c.Code == 2) e.PatternName = c.Value;
                else if (c.Code == 70 && (ToInt(c.Value) & 1) != 0) e.PatternName = "SOLID";
            }

            // HATCH 结构：实体级 10/20 是图案基准点，绝不能当成边界点。
            // 真正的边界路径在 91(环数) 之后，每个环由 92(边数) 开始，
            // 边点用 10/20(起点) 与 11/21(终点) 成对给出。
            List<Pt2> loop = null;
            double x = 0, y = 0;
            bool inLoop = false, hasX = false;
            void FlushPoint()
            {
                if (inLoop && loop != null && hasX) { loop.Add(new Pt2(x, y)); hasX = false; }
            }
            void FlushLoop()
            {
                FlushPoint();
                if (loop != null && loop.Count >= 3) e.BoundaryLoops.Add(loop);
                loop = null;
            }

            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 91: // 边界环数量，仅用于确认后面确实是边界数据
                        break;
                    case 75: // 图案角度：边界数据已结束，后面 98/10/20 是种子点，不能当边界
                    case 97:
                    case 98:
                        FlushLoop();
                        inLoop = false;
                        break;
                    case 92: // 新边界环
                        FlushLoop();
                        loop = new List<Pt2>();
                        inLoop = true;
                        break;
                    case 10:
                        if (inLoop) { FlushPoint(); x = ToDouble(c.Value); y = 0; hasX = true; }
                        break;
                    case 20:
                        if (inLoop && hasX) y = ToDouble(c.Value);
                        break;
                    case 11: // 直线边终点，也作为环上的点
                        if (inLoop) { FlushPoint(); x = ToDouble(c.Value); y = 0; hasX = true; }
                        break;
                    case 21:
                        if (inLoop && hasX) y = ToDouble(c.Value);
                        break;
                }
            }
            FlushLoop();
            return e;
        }

        private static SplineEntity ParseSpline(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new SplineEntity(), g, proxy);
            foreach (var c in g)
            {
                if (c.Code == 71) e.Degree = ToInt(c.Value);
                else if (c.Code == 70) e.Closed = (ToInt(c.Value) & 1) != 0;
            }
            // 10/20 = 控制点；11/21 = 拟合点。按出现顺序成对收集。
            double cx = 0, cy = 0, fx = 0, fy = 0;
            bool hasC = false, hasF = false;
            foreach (var c in g)
            {
                if (c.Code == 10)
                {
                    if (hasC) e.ControlPoints.Add(new Pt2(cx, cy));
                    cx = ToDouble(c.Value); hasC = true;
                }
                else if (c.Code == 20) cy = ToDouble(c.Value);
                else if (c.Code == 11)
                {
                    if (hasF) e.FitPoints.Add(new Pt2(fx, fy));
                    fx = ToDouble(c.Value); hasF = true;
                }
                else if (c.Code == 21) fy = ToDouble(c.Value);
            }
            if (hasC) e.ControlPoints.Add(new Pt2(cx, cy));
            if (hasF) e.FitPoints.Add(new Pt2(fx, fy));
            return e;
        }

        private static DimensionEntity ParseDimension(List<GroupCode> g, bool proxy)
        {
            var e = FillCommon(new DimensionEntity(), g, proxy);
            double x1 = 0, y1 = 0, x2 = 0, y2 = 0, x3 = 0, y3 = 0;
            foreach (var c in g)
            {
                switch (c.Code)
                {
                    case 10: x1 = ToDouble(c.Value); break;
                    case 20: y1 = ToDouble(c.Value); break;
                    case 13: x2 = ToDouble(c.Value); break;
                    case 23: y2 = ToDouble(c.Value); break;
                    case 14: x3 = ToDouble(c.Value); break;
                    case 24: y3 = ToDouble(c.Value); break;
                    case 1: e.Text = c.Value; break;
                    case 42: e.Measurement = ToDouble(c.Value); break;
                }
            }
            e.DefPoint1 = new Pt2(x1, y1); e.DefPoint2 = new Pt2(x2, y2); e.DefPoint3 = new Pt2(x3, y3);
            return e;
        }

        private static int ToInt(string s)
        {
            int v;
            return int.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out v) ? v : 0;
        }

        private static double ToDouble(string s)
        {
            double v;
            return double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out v) ? v : 0.0;
        }
    }
}

