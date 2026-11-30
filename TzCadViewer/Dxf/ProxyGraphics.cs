using System.Text;

namespace TzCadViewer.Dxf;

/// <summary>Bounded reader for public DWG proxy graphics chunks, not a Tianzheng private-object decoder.</summary>
public static class ProxyGraphics
{
    public static List<CadEntity> Decode(byte[] bytes, List<ImportIssue> issues, string handle, string layer)
    {
        var result = new List<CadEntity>();
        if (bytes.Length > 16 * 1024 * 1024) { issues.Add(new("缺失", "代理图形", handle, layer, "代理数据超过 16MB 读取上限。")); return result; }
        int color = 0; var matrices = new List<double[]>(); var unknown = new HashSet<uint>();
        Pt2 Transform(Pt2 p)
        {
            for (int i = matrices.Count - 1; i >= 0; i--) { var m = matrices[i]; p = new(m[0] * p.X + m[1] * p.Y + m[3], m[4] * p.X + m[5] * p.Y + m[7]); }
            return p;
        }
        void Add(CadEntity e) { e.ColorIndex = color; e.Layer = "0"; e.IsProxy = true; result.Add(e); }
        for (int offset = 8; offset <= bytes.Length - 8 && result.Count < 100000;)
        {
            uint size = BitConverter.ToUInt32(bytes, offset), kind = BitConverter.ToUInt32(bytes, offset + 4);
            if (size < 8 || size > bytes.Length - offset) { issues.Add(new("缺失", "代理图形", handle, layer, "代理图形块长度损坏。")); break; }
            using var stream = new MemoryStream(bytes, offset + 8, (int)size - 8, false);
            using var r = new BinaryReader(stream);
            double D() => r.ReadDouble();
            Pt2 Point3() { double x = D(), y = D(); D(); return new(x, y); }
            string Str(bool unicode)
            {
                var data = new List<byte>();
                while (stream.Position < stream.Length)
                {
                    byte b = r.ReadByte(); if (!unicode) { if (b == 0) break; data.Add(b); }
                    else { byte next = r.ReadByte(); if (b == 0 && next == 0) break; data.Add(b); data.Add(next); }
                }
                return unicode ? Encoding.Unicode.GetString(data.ToArray()) : Encoding.GetEncoding(936).GetString(data.ToArray());
            }
            try
            {
                switch (kind)
                {
                    case 2:
                    case 4:
                        var center = Point3(); double radius = D();
                        double start = 0, sweep = Math.Tau;
                        if (kind == 4) { var normal = Point3(); var dir = Point3(); start = Math.Atan2(dir.Y, dir.X); sweep = D() * (normal.X == 0 && normal.Y == 0 ? 1 : 1); }
                        var circle = new PolylineEntity();
                        int n = Math.Clamp((int)(Math.Abs(sweep) / Math.Tau * 128), 8, 512);
                        for (int j = 0; j <= n; j++) { double a = start + sweep * j / n; circle.Points.Add(Transform(new(center.X + radius * Math.Cos(a), center.Y + radius * Math.Sin(a)))); }
                        Add(circle); break;
                    case 6: case 7: case 32:
                        int count = checked((int)r.ReadUInt32()); if (count < 0 || count > 1000000) throw new InvalidDataException();
                        var poly = new PolylineEntity { Closed = kind == 7 };
                        for (int j = 0; j < count; j++) poly.Points.Add(Transform(Point3()));
                        Add(poly); break;
                    case 10: case 36: case 11: case 38:
                        var p = Point3(); Point3(); var direction = Point3();
                        double height, width, oblique; string text;
                        if (kind == 10 || kind == 36) { height = D(); width = D(); oblique = D(); text = Str(kind == 36); }
                        else
                        {
                            text = Str(kind == 38); r.ReadUInt32(); r.ReadUInt32(); height = D(); width = D(); oblique = D();
                        }
                        var origin = Transform(p); var end = Transform(new(p.X + direction.X, p.Y + direction.Y));
                        var vertical = Transform(new(p.X, p.Y + height));
                        Add(new TextEntity { Position = origin, Height = Math.Sqrt(Math.Pow(vertical.X - origin.X, 2) + Math.Pow(vertical.Y - origin.Y, 2)), WidthFactor = width, Rotation = Math.Atan2(end.Y - origin.Y, end.X - origin.X) * 180 / Math.PI, Value = LibreDwgReader.CleanText(text) });
                        break;
                    case 14: color = (int)r.ReadUInt32(); break;
                    case 29: case 30:
                        if (matrices.Count < 64) { var matrix = new double[16]; for (int j = 0; j < 16; j++) matrix[j] = D(); matrices.Add(matrix); } break;
                    case 31: if (matrices.Count > 0) matrices.RemoveAt(matrices.Count - 1); break;
                    case 16: case 18: case 20: case 22: case 23: case 24:
                        unknown.Add(kind); break;
                    default: unknown.Add(kind); break;
                }
            }
            catch (Exception ex) when (ex is EndOfStreamException or InvalidDataException or OverflowException)
            { issues.Add(new("缺失", "代理图形", handle, layer, $"代理指令 {kind} 数据不完整。")); }
            offset += (int)size;
        }
        if (unknown.Count > 0) issues.Add(new("精度", "代理图形", handle, layer, "尚未支持的代理指令/样式：" + string.Join(",", unknown.Order())));
        return result;
    }
}
