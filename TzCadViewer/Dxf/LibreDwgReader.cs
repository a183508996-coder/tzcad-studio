using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace TzCadViewer.Dxf;

/// <summary>Preserves object handles and cached table/dimension blocks, including duplicate *T names.</summary>
public sealed class LibreDwgReader
{
    private CadDocument doc = new();
    private Dictionary<long, JsonElement> objects;
    private Dictionary<int, string> classes;
    private Dictionary<long, CadEntity> parsed = new();
    private static JsonElement G(JsonElement o, string key) => o.ValueKind == JsonValueKind.Object && o.TryGetProperty(key, out var v) ? v : default;
    private static string S(JsonElement o, string key, string fallback = "") => G(o, key).ValueKind == JsonValueKind.String ? G(o, key).GetString() : fallback;
    private static double N(JsonElement o, string key, double fallback = 0) => G(o, key).ValueKind == JsonValueKind.Number && G(o, key).TryGetDouble(out var n) && double.IsFinite(n) ? n : fallback;
    private static IEnumerable<JsonElement> A(JsonElement o, string key) => G(o, key).ValueKind == JsonValueKind.Array ? G(o, key).EnumerateArray() : Enumerable.Empty<JsonElement>();
    private static double Num(JsonElement a, int i, double fallback = 0) => a.ValueKind == JsonValueKind.Array && a.GetArrayLength() > i && a[i].ValueKind == JsonValueKind.Number ? a[i].GetDouble() : fallback;
    private static Pt2 P(JsonElement o, string key) => Point(G(o, key));
    private static Pt2 Point(JsonElement a) => new(Num(a, 0), Num(a, 1));
    private static long Ref(JsonElement a) => (long)Num(a, a.ValueKind == JsonValueKind.Array && a.GetArrayLength() > 3 ? 3 : 2);
    private JsonElement Obj(long h) => objects.GetValueOrDefault(h);
    private string Name(long h) => S(Obj(h), "name", "0");
    private string BlockKey(long h) => "@" + h.ToString("X");

    public static CadDocument Read(string jsonPath, string source)
    {
        byte[] bytes = File.ReadAllBytes(jsonPath);
        // LibreDWG emits bare nan/inf in some viewport data. Preserve all strings and byte positions.
        bool quoted = false, escape = false;
        for (int i = 0; i < bytes.Length; i++)
        {
            byte b = bytes[i];
            if (quoted) { if (escape) escape = false; else if (b == 92) escape = true; else if (b == 34) quoted = false; continue; }
            if (b == 34) { quoted = true; continue; }
            if (i + 2 < bytes.Length && (b == 110 && bytes[i + 1] == 97 && bytes[i + 2] == 110 || b == 105 && bytes[i + 1] == 110 && bytes[i + 2] == 102))
            { bytes[i] = 48; bytes[i + 1] = bytes[i + 2] = 32; i += 2; }
        }
        using var json = JsonDocument.Parse(bytes, new JsonDocumentOptions { MaxDepth = 128 });
        var reader = new LibreDwgReader();
        return reader.ReadDocument(json.RootElement, source);
    }

    private CadDocument ReadDocument(JsonElement root, string source)
    {
        objects = A(root, "OBJECTS").ToDictionary(o => Ref(G(o, "handle")));
        classes = A(root, "CLASSES").ToDictionary(c => (int)N(c, "number"), c => S(c, "dxfname"));
        doc.SourceFile = source; doc.DwgVersion = S(G(root, "FILEHEADER"), "version");
        doc.Units = (int)N(G(root, "HEADER"), "INSUNITS") switch { 4 => "毫米", 5 => "厘米", 6 => "米", 1 => "英寸", _ => "图纸单位" };
        foreach (var o in objects.Values)
        {
            string type = S(o, "object");
            if (type == "LAYER")
            {
                var color = G(o, "color"); int ci = (int)N(color, "index", 7); int flags = (int)N(o, "flag0");
                var layer = new LayerInfo { Name = S(o, "name"), ColorIndex = Math.Abs(ci), IsOff = ci < 0 || N(o, "off") != 0, IsFrozen = (flags & 1) != 0, IsLocked = (flags & 4) != 0, LineType = Name(Ref(G(o, "ltype"))) };
                if (S(color, "rgb").StartsWith("c3", StringComparison.OrdinalIgnoreCase)) layer.ColorIndex = Convert.ToInt32(S(color, "rgb")[2..], 16);
                if (S(color, "rgb").StartsWith("c2", StringComparison.OrdinalIgnoreCase)) layer.TrueColor = Convert.ToInt32(S(color, "rgb")[2..], 16);
                doc.Layers[layer.Name] = layer;
            }
            if (type == "STYLE") doc.Fonts[S(o, "name")] = S(o, "font_file", S(o, "font_file_name", S(o, "font")));
            if (type == "LTYPE") doc.LineTypes[S(o, "name")] = A(o, "dashes").Select(d => N(d, "length")).ToArray();
            if (type == "BLOCK_HEADER") { long h = Ref(G(o, "handle")); doc.Blocks[BlockKey(h)] = new(); doc.BlockNames[BlockKey(h)] = S(o, "name"); }
        }
        foreach (var b in objects.Values.Where(o => S(o, "object") == "BLOCK_HEADER"))
        {
            long bh = Ref(G(b, "handle")); var list = doc.Blocks[BlockKey(bh)];
            foreach (var h in A(b, "entities")) { var e = Parse(Ref(h)); if (e != null) list.Add(e); }
            string name = S(b, "name");
            if (name == "*Model_Space") { doc.Entities = list; doc.SourceEntityCount = A(b, "entities").Count(); doc.SourceModelHandles = A(b, "entities").Select(h => Ref(h).ToString("X")).ToHashSet(StringComparer.OrdinalIgnoreCase); doc.Spaces["模型"] = list; }
            if (name.StartsWith("*Paper_Space"))
            {
                string layout = S(Obj(Ref(G(b, "layout"))), "layout_name", S(Obj(Ref(G(b, "layout"))), "name", name));
                doc.Spaces[layout] = list;
            }
        }
        doc.AllIssues = doc.Issues;
        doc.RecalcExtents();
        return doc;
    }

    private CadEntity Parse(long h)
    {
        if (parsed.TryGetValue(h, out var cached)) return cached;
        var o = Obj(h); if (o.ValueKind != JsonValueKind.Object) return null;
        string type = S(o, "entity"); if (type.Length == 0) return null;
        CadEntity e = null;
        switch (type)
        {
            case "LINE": e = new LineEntity { Start = P(o, "start"), End = P(o, "end") }; break;
            case "CIRCLE": e = new CircleEntity { Center = P(o, "center"), Radius = N(o, "radius") }; break;
            case "ARC": e = new ArcEntity { Center = P(o, "center"), Radius = N(o, "radius"), StartAngle = N(o, "start_angle") * 180 / Math.PI, EndAngle = N(o, "end_angle") * 180 / Math.PI }; break;
            case "ELLIPSE": e = new EllipseEntity { Center = P(o, "center"), MajorAxis = P(o, "sm_axis"), Ratio = N(o, "axis_ratio", 1), StartParam = N(o, "start_angle"), EndParam = N(o, "end_angle", Math.Tau) }; break;
            case "POINT": e = new PointEntity { Location = new(N(o, "x"), N(o, "y")) }; break;
            case "LWPOLYLINE":
            case "LEADER": e = new PolylineEntity { Points = A(o, "points").Select(Point).ToList(), Bulges = A(o, "bulges").Select(v => v.GetDouble()).ToList(), HasBulges = A(o, "bulges").Any(), Closed = type == "LWPOLYLINE" && ((int)N(o, "flag") & 512) != 0 }; break;
            case "POLYLINE_2D":
            case "POLYLINE_3D":
                var vertices = A(o, "vertex").Select(r => Obj(Ref(r))).ToArray();
                e = new PolylineEntity { Points = vertices.Select(v => P(v, "point")).ToList(), Bulges = vertices.Select(v => N(v, "bulge")).ToList(), HasBulges = true, Closed = ((int)N(o, "flag") & 1) != 0 }; break;
            case "TEXT":
            case "ATTRIB":
            case "ATTDEF":
                e = new TextEntity { Position = P(o, "ins_pt"), Height = N(o, "height", 2.5), Rotation = N(o, "rotation") * 180 / Math.PI, WidthFactor = N(o, "width_factor", 1), Value = CleanText(S(o, "text_value")), StyleName = Name(Ref(G(o, "style"))), HorizontalAlign = (int)N(o, "horiz_alignment"), VerticalAlign = (int)N(o, "vert_alignment"), AlignPoint = P(o, "alignment_pt"), HasAlignPoint = G(o, "alignment_pt").ValueKind == JsonValueKind.Array }; break;
            case "MTEXT":
                var dir = P(o, "x_axis_dir");
                var widthMatch = Regex.Match(S(o, "text"), @"\\W([0-9.]+);");
                double widthFactor = widthMatch.Success && double.TryParse(widthMatch.Groups[1].Value, NumberStyles.Float, CultureInfo.InvariantCulture, out var wf) ? wf : 1;
                e = new MTextEntity { Position = P(o, "ins_pt"), Height = N(o, "text_height", 2.5), Width = N(o, "rect_width"), WidthFactor = widthFactor, Rotation = Math.Atan2(dir.Y, dir.X) * 180 / Math.PI, Value = CleanText(S(o, "text")), Attachment = (int)N(o, "attachment", 1), StyleName = Name(Ref(G(o, "style"))) }; break;
            case "INSERT":
            case "MINSERT":
                var bh = Ref(G(o, "block_header"));
                var ins = new InsertEntity { BlockName = BlockKey(bh), BasePoint = P(Obj(bh), "base_pt"), Position = P(o, "ins_pt"), XScale = Num(G(o, "scale"), 0, 1), YScale = Num(G(o, "scale"), 1, 1), Rotation = N(o, "rotation") * 180 / Math.PI, RowCount = (int)N(o, "num_rows", 1), ColumnCount = (int)N(o, "num_cols", 1), RowSpacing = N(o, "row_spacing"), ColumnSpacing = N(o, "col_spacing") };
                foreach (var r in A(o, "attribs")) { var attr = Parse(Ref(r)); if (attr != null) ins.Attributes.Add(attr); }
                FindClip(o, ins);
                e = ins; break;
            case "TABLE":
                long tableBlock = Ref(G(o, "block_header"));
                if (tableBlock != 0 && doc.Blocks.ContainsKey(BlockKey(tableBlock)))
                { e = new InsertEntity { BlockName = BlockKey(tableBlock), BasePoint = P(Obj(tableBlock), "base_pt"), Position = P(o, "ins_pt"), Rotation = N(o, "rotation") * 180 / Math.PI }; doc.RecoveredTables++; }
                else e = Proxy(o, type);
                break;
            case "SOLID":
            case "TRACE":
            case "3DFACE": e = new SolidEntity { P1 = P(o, "corner1"), P2 = P(o, "corner2"), P3 = P(o, "corner4"), P4 = P(o, "corner3") }; break;
            case "SPLINE": e = new SplineEntity { Degree = (int)N(o, "degree", 3), Closed = ((int)N(o, "splineflags") & 1) != 0, FitPoints = A(o, "fit_pts").Select(Point).ToList(), ControlPoints = A(o, "ctrl_pts").Select(v => v.ValueKind == JsonValueKind.Object ? new Pt2(N(v, "x"), N(v, "y")) : Point(v)).ToList(), Knots = A(o, "knots").Select(v => v.GetDouble()).ToList(), Weights = A(o, "ctrl_pts").Select(v => N(v, "w", N(v, "weight", 1))).ToList() }; break;
            case "HATCH": e = Hatch(o); break;
            case "BLOCK": case "ENDBLK": case "SEQEND": case "VERTEX_2D": case "VERTEX_3D": return null;
            default:
                if (type.StartsWith("DIMENSION") && Ref(G(o, "block")) is long dim && dim != 0)
                    e = new InsertEntity { BlockName = BlockKey(dim), Position = new Pt2(0, 0) };
                else e = Proxy(o, classes.GetValueOrDefault((int)N(o, "type"), type));
                break;
        }
        if (e == null) return null;
        e.Handle = h.ToString("X"); e.Layer = Name(Ref(G(o, "layer"))); e.SourceType = type;
        e.AttributeConstant = ((int)N(o, "flags") & 2) != 0;
        if (type is "LWPOLYLINE" or "POLYLINE_2D" or "CIRCLE" or "ARC" or "TEXT" or "ATTRIB" or "ATTDEF" or "INSERT" or "MINSERT" or "SOLID" or "HATCH")
        {
            var normal = G(o, "extrusion"); double nx = Num(normal, 0), ny = Num(normal, 1), nz = Num(normal, 2, 1);
            double length = Math.Sqrt(nx * nx + ny * ny + nz * nz);
            if (length > 1e-12 && (Math.Abs(nx) > 1e-12 || Math.Abs(ny) > 1e-12 || nz < 0))
            {
                nx /= length; ny /= length; nz /= length;
                double ax = Math.Abs(nx) < 1.0/64 && Math.Abs(ny) < 1.0/64 ? nz : -ny;
                double ay = Math.Abs(nx) < 1.0/64 && Math.Abs(ny) < 1.0/64 ? 0 : nx;
                double az = Math.Abs(nx) < 1.0/64 && Math.Abs(ny) < 1.0/64 ? -nx : 0;
                double al = Math.Sqrt(ax * ax + ay * ay + az * az); ax /= al; ay /= al; az /= al;
                double bx = ny * az - nz * ay, by = nz * ax - nx * az;
                double elevation = N(o, "elevation", Num(G(o, type is "CIRCLE" or "ARC" ? "center" : "ins_pt"), 2));
                e.Ocs = new[] { ax, ay, bx, by, nx * elevation, ny * elevation };
            }
        }
        e.Invisible = N(o, "invisible") != 0 || type == "ATTRIB" && ((int)N(o, "flags") & 1) != 0;
        e.LineTypeName = Ref(G(o, "ltype")) != 0 ? Name(Ref(G(o, "ltype"))) : "BYLAYER";
        e.LineTypeScale = N(o, "ltype_scale", 1);
        int lw = (int)N(o, "linewt", 29);
        int[] weights = { 0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200, 211 };
        e.LineWeight = lw >= 0 && lw < weights.Length ? weights[lw] / 100.0 : .18;
        var color = G(o, "color"); e.ColorIndex = (int)N(color, "index", S(color, "rgb") == "000000" ? 0 : 256);
        string rgb = S(color, "rgb"); if (rgb.StartsWith("c2", StringComparison.OrdinalIgnoreCase) && rgb.Length == 8) e.TrueColor = Convert.ToInt32(rgb[2..], 16);
        parsed[h] = e;
        return e;
    }

    private CadEntity Proxy(JsonElement o, string type)
    {
        string layer = Name(Ref(G(o, "layer"))), handle = Ref(G(o, "handle")).ToString("X");
        var e = new UnknownEntity { DxfType = type, IsProxy = true };
        doc.ProxyEntityCount++;
        string hex = S(o, "preview");
        if (hex.Length > 16)
        {
            try { e.Graphics = ProxyGraphics.Decode(Convert.FromHexString(hex), doc.Issues, handle, layer); }
            catch (FormatException) { }
        }
        if (e.Graphics.Count == 0) doc.Issues.Add(new("缺失", type, handle, layer, type.StartsWith("TCH_") ? "天正对象没有可绘制的代理图形。需要天正原生图形导出或配套解释器；未猜测补画。" : "此实体暂无可用显示几何；ACIS 曲面/实体等尚未支持，请核对原生 CAD 显示。"));
        return e;
    }

    private void FindClip(JsonElement insert, InsertEntity ins)
    {
        var dict = Obj(Ref(G(insert, "xdicobjhandle")));
        IEnumerable<JsonElement> References(JsonElement dictionary)
        {
            var items = G(dictionary, "items");
            if (items.ValueKind == JsonValueKind.Object) return items.EnumerateObject().Select(p => p.Value);
            return A(dictionary, "items").Select(i => G(i, "itemhandle"));
        }
        foreach (var r in References(dict))
        {
            var nested = Obj(Ref(r));
            foreach (var s in References(nested))
            {
                var filter = Obj(Ref(s));
                if (S(filter, "object") != "SPATIAL_FILTER" || N(filter, "display_boundary_on") == 0) continue;
                var pts = A(filter, "clip_verts").Select(Point).ToList();
                var matrix = A(filter, "inverse_transform").Select(x => x.GetDouble()).ToArray();
                if (matrix.Length >= 8) pts = pts.Select(p => new Pt2(matrix[0] * p.X + matrix[1] * p.Y + matrix[3], matrix[4] * p.X + matrix[5] * p.Y + matrix[7])).ToList();
                ins.Clip = pts;
            }
        }
    }

    private HatchEntity Hatch(JsonElement o)
    {
        var e = new HatchEntity { PatternName = S(o, "name", "SOLID") };
        e.PatternLines = A(o, "deflines").Select(l => new HatchPatternLine(N(l, "angle"), P(l, "pt0"), P(l, "offset"), A(l, "dashes").Select(v => v.GetDouble()).ToArray())).ToList();
        foreach (var loop in A(o, "paths"))
        {
            var pts = new List<Pt2>();
            var poly = A(loop, "polyline_paths").ToArray();
            for (int j = 0; j < poly.Length; j++)
            {
                var a = P(poly[j], "point"); pts.Add(a); double bulge = N(poly[j], "bulge");
                if (Math.Abs(bulge) > 1e-10)
                {
                    var b = P(poly[(j+1)%poly.Length], "point"); double dx = b.X-a.X, dy=b.Y-a.Y;
                    double cx=(a.X+b.X)/2-dy*(1-bulge*bulge)/(4*bulge), cy=(a.Y+b.Y)/2+dx*(1-bulge*bulge)/(4*bulge);
                    double radius=Math.Sqrt(dx*dx+dy*dy)*(1+bulge*bulge)/(4*Math.Abs(bulge)), start=Math.Atan2(a.Y-cy,a.X-cx), sweep=4*Math.Atan(bulge);
                    for(int k=1;k<=48;k++){double angle=start+sweep*k/48;pts.Add(new(cx+radius*Math.Cos(angle),cy+radius*Math.Sin(angle)));}
                }
            }
            foreach (var seg in A(loop, "segs"))
            {
                int curve = (int)N(seg, "curve_type");
                if (curve == 1) { pts.Add(P(seg, "first_endpoint")); pts.Add(P(seg, "second_endpoint")); }
                else if (curve == 2)
                {
                    var center = P(seg, "center"); double a = N(seg, "start_angle"), end = N(seg, "end_angle"), radius = N(seg, "radius");
                    if (N(seg, "is_ccw", 1) != 0) { while (end < a) end += Math.Tau; } else { while (end > a) end -= Math.Tau; }
                    for (int i = 0; i <= 48; i++) { double t = a + (end - a) * i / 48; pts.Add(new(center.X + radius * Math.Cos(t), center.Y + radius * Math.Sin(t))); }
                }
                else if (curve == 3)
                {
                    var center=P(seg,"center");var major=P(seg,"endpoint");double ratio=N(seg,"minor_major_ratio",1),start=N(seg,"start_angle"),end=N(seg,"end_angle");
                    if(N(seg,"is_ccw",1)!=0){while(end<start)end+=Math.Tau;}else{while(end>start)end-=Math.Tau;}
                    for(int i=0;i<=96;i++){double t=start+(end-start)*i/96;pts.Add(new(center.X+major.X*Math.Cos(t)-major.Y*ratio*Math.Sin(t),center.Y+major.Y*Math.Cos(t)+major.X*ratio*Math.Sin(t)));}
                }
                else if (curve == 4)
                {
                    var spline=new SplineEntity{Degree=(int)N(seg,"degree",3),Knots=A(seg,"knots").Select(x=>x.GetDouble()).ToList(),ControlPoints=A(seg,"control_points").Select(v=>P(v,"point")).ToList(),Weights=A(seg,"control_points").Select(v=>N(v,"weight",1)).ToList()};
                    pts.AddRange(TzCadViewer.Rendering.CadRenderer.EvaluateSpline(spline));
                }
            }
            if (pts.Count >= 3) e.BoundaryLoops.Add(pts);
        }
        return e;
    }

    public static string CleanText(string text)
    {
        text = Regex.Replace(text, @"\\U\+([0-9a-fA-F]{4})", m => ((char)Convert.ToInt32(m.Groups[1].Value, 16)).ToString());
        text = text.Replace("\\P", "\n").Replace("\\~", " ").Replace("%%d", "°").Replace("%%p", "±").Replace("%%c", "Ø").Replace("%%C", "Ø");
        text = Regex.Replace(text, @"\\[AaCcFfHhQqTtWw][^;]*;", "");
        text = Regex.Replace(text, @"\\S([^;]*);", m => m.Groups[1].Value.Replace('^', '/').Replace('#', '/'));
        return text.Replace("{", "").Replace("}", "").Replace("\\L", "").Replace("\\l", "");
    }
}
