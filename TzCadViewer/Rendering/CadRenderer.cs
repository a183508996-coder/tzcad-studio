using SkiaSharp;
using System.Text;
using TzCadViewer.Dxf;

namespace TzCadViewer.Rendering;

public sealed class ScenePrimitive
{
    public CadEntity Entity, TopEntity;
    public List<Pt2> Points = new();
    public List<Pt2> SnapPoints = new();
    public string Text, Layer;
    public string[] ParentLayers = Array.Empty<string>();
    public List<List<Pt2>> Clips = new();
    public List<List<Pt2>> Contours;
    public List<HatchPatternLine> Patterns;
    public double[] Dashes;
    public bool Closed, Filled;
    public (byte r, byte g, byte b) Color;
    public double Height, Rotation, WidthFactor = 1;
    public double WrapWidth;
    public int Align, Attachment;
    public string FontStyle;
    public double MinX, MinY, MaxX, MaxY;
    public int Order;
    public bool Intersects(double x0, double y0, double x1, double y1) => MaxX >= x0 && MinX <= x1 && MaxY >= y0 && MinY <= y1;
}

internal readonly record struct Affine(double A, double B, double C, double D, double X, double Y)
{
    public static Affine Identity => new(1, 0, 0, 1, 0, 0);
    public Pt2 Map(Pt2 p) => new(A * p.X + C * p.Y + X, B * p.X + D * p.Y + Y);
    public Affine Then(Affine inner) => new(A * inner.A + C * inner.B, B * inner.A + D * inner.B, A * inner.C + C * inner.D, B * inner.C + D * inner.D, A * inner.X + C * inner.Y + X, B * inner.X + D * inner.Y + Y);
}

public sealed class CadRenderer : IDisposable
{
    private readonly CadDocument _doc;
    private readonly Viewport _vp;
    private readonly List<ScenePrimitive> _scene = new();
    private readonly HashSet<string> _visited = new();
    private readonly HashSet<string> _activeUnknown = new();
    private readonly HashSet<ImportIssue> _runtimeIssues = new();
    private readonly Dictionary<string, SKTypeface> _fonts = new(StringComparer.OrdinalIgnoreCase);
    private readonly SKPaint _paint = new() { IsAntialias = true, StrokeWidth = 1, StrokeJoin = SKStrokeJoin.Round };
    private readonly SKPaint _text = new() { IsAntialias = true };
    private readonly Node _index;
    private sealed class Node
    {
        public double X0, Y0, X1, Y1;
        public Node Left, Right;
        public ScenePrimitive[] Items;
    }
    public IReadOnlyList<ScenePrimitive> Scene => _scene;
    public int LastDrawnCount { get; private set; }
    public int LastSkippedCount { get; private set; }
    public bool ShowLineweights { get; set; }
    public string IsolatedLayer { get; set; }
    public CadRenderer(CadDocument doc, Viewport vp)
    {
        _doc = doc; _vp = vp;
        foreach (var e in doc.Entities) Flatten(e, e, Affine.Identity, "0", (255, 255, 255), Array.Empty<string>(), new(), new HashSet<string>(), 0);
        doc.ProxyEntityCount = _activeUnknown.Count;
        doc.AllIssues ??= doc.Issues;
        doc.Issues = doc.AllIssues.Where(i => i.Handle.Length == 0 || _visited.Contains(i.Handle)).ToList();
        doc.Issues.AddRange(_runtimeIssues);
        _index = Build(_scene.ToArray(), 0);
        var visibleScene = _scene.Where(Visible).ToArray();
        if (visibleScene.Length > 0)
        {
            doc.MinX = visibleScene.Min(p => p.MinX); doc.MinY = visibleScene.Min(p => p.MinY);
            doc.MaxX = visibleScene.Max(p => p.MaxX); doc.MaxY = visibleScene.Max(p => p.MaxY);
        }
        var shx = doc.Fonts.Values.Where(f => !string.IsNullOrEmpty(f) && (!System.IO.Path.HasExtension(f) || f.EndsWith(".shx", StringComparison.OrdinalIgnoreCase))).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
        if (shx.Length > 0 && !doc.Issues.Any(i => i.Type == "字体")) doc.Issues.Add(new("精度", "字体", "", "", "SHX 字形暂以系统字体替代，请核对字宽和特殊符号：" + string.Join("、", shx)));
        if (_scene.Any(p => p.Entity is SplineEntity s && (s.ControlPoints.Count <= s.Degree || s.Knots.Count != s.ControlPoints.Count + s.Degree + 1)))
            doc.Issues.Add(new("精度", "拟合样条", "", "", "仅有拟合点的样条暂按拟合点折线显示；有控制点和节点矢量的样条按 NURBS 采样。"));
        if (_scene.Any(p => p.Patterns?.Any(l => l.Dashes.Length > 0) == true))
            doc.Issues.Add(new("精度", "填充图案", "", "", "填充图案支持方向和间距；图案短划线样式以连续线近似，过密图案随缩放简化。"));
        if (_scene.Any(p => p.Entity is MTextEntity))
            doc.Issues.Add(new("精度", "多行文字", "", "", "支持换行、宽度与对齐；富文本分段字体、行距、堆叠及字段的原生排版尚未完全还原。"));
    }
    private static Node Build(ScenePrimitive[] p, int depth)
    {
        if (p.Length == 0) return null;
        var n = new Node { X0 = p.Min(p => p.MinX), Y0 = p.Min(p => p.MinY), X1 = p.Max(p => p.MaxX), Y1 = p.Max(p => p.MaxY) };
        if (p.Length <= 24) { n.Items = p; return n; }
        bool x = n.X1 - n.X0 > n.Y1 - n.Y0;
        Array.Sort(p, (a, b) => (x ? a.MinX + a.MaxX : a.MinY + a.MaxY).CompareTo(x ? b.MinX + b.MaxX : b.MinY + b.MaxY));
        int mid = p.Length / 2; n.Left = Build(p[..mid], depth + 1); n.Right = Build(p[mid..], depth + 1); return n;
    }
    private void Query(Node n, double x0, double y0, double x1, double y1, List<ScenePrimitive> output)
    {
        if (n == null || n.X1 < x0 || n.X0 > x1 || n.Y1 < y0 || n.Y0 > y1) return;
        if (n.Items != null) { foreach (var p in n.Items) if (p.Intersects(x0, y0, x1, y1) && Visible(p)) output.Add(p); }
        else { Query(n.Left, x0, y0, x1, y1, output); Query(n.Right, x0, y0, x1, y1, output); }
    }
    private bool Visible(ScenePrimitive p) => (IsolatedLayer == null || string.Equals(p.Layer, IsolatedLayer, StringComparison.OrdinalIgnoreCase)) && (!_doc.Layers.TryGetValue(p.Layer, out var layer) || layer.Visible) && p.ParentLayers.All(l => !_doc.Layers.TryGetValue(l, out var a) || a.Visible);
    private void Flatten(CadEntity e, CadEntity top, Affine m, string parentLayer, (byte r, byte g, byte b) parentColor, string[] parents, List<List<Pt2>> clips, HashSet<string> stack, int depth)
    {
        if (e.Invisible) return;
        if (depth > 64 || _scene.Count > 2000000) { _runtimeIssues.Add(new("缺失","渲染上限",top.Handle,top.Layer,"达到块嵌套/几何数量上限，部分内容未绘制。")); return; }
        _visited.Add(e.Handle);
        var parentMatrix = m;
        if (e.Ocs is {Length: 6} ocs) m = m.Then(new(ocs[0], ocs[1], ocs[2], ocs[3], ocs[4], ocs[5]));
        if (depth > 0 && e.SourceType == "ATTDEF" && !e.AttributeConstant) return;
        string layer = e.Layer == "0" ? parentLayer : e.Layer;
        (byte r, byte g, byte b) color = e.TrueColor >= 0 ? AciColor.FromTrueColor(e.TrueColor) : e.ColorIndex == 0 ? parentColor : e.ColorIndex == 256 ? (_doc.Layers.TryGetValue(layer, out var l) ? l.GetColor() : ((byte)255, (byte)255, (byte)255)) : AciColor.FromIndex(e.ColorIndex);
        if (e is InsertEntity ins)
        {
            if (!stack.Add(ins.BlockName)) return;
            if (_doc.Blocks.TryGetValue(ins.BlockName, out var block))
            {
                double a = ins.Rotation * Math.PI / 180, co = Math.Cos(a), si = Math.Sin(a);
                for (int row = 0; row < Math.Clamp(ins.RowCount, 1, 256); row++)
                for (int col = 0; col < Math.Clamp(ins.ColumnCount, 1, 256); col++)
                {
                    double sx = ins.XScale, sy = ins.YScale;
                    double ox = col * ins.ColumnSpacing - ins.BasePoint.X * sx, oy = row * ins.RowSpacing - ins.BasePoint.Y * sy;
                    var local = new Affine(co * sx, si * sx, -si * sy, co * sy, ins.Position.X + co * ox - si * oy, ins.Position.Y + si * ox + co * oy);
                    var next = m.Then(local); var nextClips = new List<List<Pt2>>(clips);
                    if (ins.Clip.Count >= 2)
                    {
                        var cp = ins.Clip;
                        if (cp.Count == 2) cp = new() { cp[0], new(cp[1].X, cp[0].Y), cp[1], new(cp[0].X, cp[1].Y) };
                        nextClips.Add(cp.Select(next.Map).ToList());
                    }
                    var chain = parents.Append(layer).ToArray();
                    foreach (var child in block) Flatten(child, top, next, layer, color, chain, nextClips, stack, depth + 1);
                }
            }
            else _runtimeIssues.Add(new("缺失","缺少图块",top.Handle,top.Layer,"找不到引用的图块定义："+ins.BlockName));
            foreach (var attr in ins.Attributes) Flatten(attr, top, parentMatrix, layer, color, parents.Append(layer).ToArray(), clips, stack, depth + 1);
            stack.Remove(ins.BlockName); return;
        }
        if (e is UnknownEntity u) { _activeUnknown.Add(e.Handle); foreach (var child in u.Graphics) Flatten(child, top, m, layer, color, parents, clips, stack, depth + 1); return; }
        var p = new ScenePrimitive { Entity = e, TopEntity = top, Layer = layer, ParentLayers = parents, Clips = clips, Color = color, Order = _scene.Count };
        string linetype = e.LineTypeName.Equals("BYLAYER", StringComparison.OrdinalIgnoreCase) ? _doc.Layers.GetValueOrDefault(layer)?.LineType : e.LineTypeName;
        if (linetype != null && _doc.LineTypes.TryGetValue(linetype, out var dashes) && dashes.Length > 0)
        {
            double scale = Math.Sqrt(Math.Abs(m.A * m.D - m.B * m.C)) * e.LineTypeScale;
            p.Dashes = dashes.Select(d => Math.Abs(d) * scale).ToArray(); if(p.Dashes.Length%2!=0)p.Dashes=p.Dashes.Concat(p.Dashes).ToArray();
        }
        void Curve(Pt2 center, double rx, double ry, double rotation, double start, double sweep)
        {
            int n = Math.Clamp((int)Math.Ceiling(Math.Abs(sweep) * 24), 8, 256);
            double co = Math.Cos(rotation), si = Math.Sin(rotation);
            for (int i = 0; i <= n; i++) { double a = start + sweep * i / n, x = rx * Math.Cos(a), y = ry * Math.Sin(a); p.Points.Add(m.Map(new(center.X + x * co - y * si, center.Y + x * si + y * co))); }
        }
        switch (e)
        {
            case LineEntity line: p.Points.Add(m.Map(line.Start)); p.Points.Add(m.Map(line.End)); break;
            case PolylineEntity poly:
                for (int i = 0; i < poly.Points.Count; i++)
                {
                    Pt2 a = poly.Points[i]; p.Points.Add(m.Map(a));
                    if (i == poly.Points.Count - 1 && !poly.Closed) break;
                    Pt2 b = poly.Points[(i + 1) % poly.Points.Count]; double bulge = i < poly.Bulges.Count ? poly.Bulges[i] : 0;
                    if (Math.Abs(bulge) > 1e-10)
                    {
                        double dx = b.X - a.X, dy = b.Y - a.Y, length = Math.Sqrt(dx * dx + dy * dy), bulgeSweep = 4 * Math.Atan(bulge);
                        double cx = (a.X + b.X) / 2 - dy * (1 - bulge * bulge) / (4 * bulge), cy = (a.Y + b.Y) / 2 + dx * (1 - bulge * bulge) / (4 * bulge);
                        Curve(new(cx, cy), length * (1 + bulge * bulge) / (4 * Math.Abs(bulge)), length * (1 + bulge * bulge) / (4 * Math.Abs(bulge)), 0, Math.Atan2(a.Y - cy, a.X - cx), bulgeSweep);
                    }
                }
                p.Closed = poly.Closed; break;
            case CircleEntity c: Curve(c.Center, c.Radius, c.Radius, 0, 0, Math.Tau); p.Closed = true; break;
            case ArcEntity a:
                double sweep = a.EndAngle - a.StartAngle; while (sweep <= 0) sweep += 360;
                Curve(a.Center, a.Radius, a.Radius, 0, a.StartAngle * Math.PI / 180, sweep * Math.PI / 180); break;
            case EllipseEntity el:
                double radius = Math.Sqrt(el.MajorAxis.X * el.MajorAxis.X + el.MajorAxis.Y * el.MajorAxis.Y), sw = el.EndParam - el.StartParam; while (sw <= 0) sw += Math.Tau;
                Curve(el.Center, radius, radius * el.Ratio, Math.Atan2(el.MajorAxis.Y, el.MajorAxis.X), el.StartParam, sw); break;
            case PointEntity pt: p.Points.Add(m.Map(pt.Location)); break;
            case TextEntity text:
                var at = text.HasAlignPoint && (text.HorizontalAlign > 0 || text.VerticalAlign > 0) ? text.AlignPoint : text.Position;
                p.Points.Add(m.Map(at)); p.Text = text.Value; p.Height = text.Height; p.Rotation = text.Rotation; p.WidthFactor = text.WidthFactor; p.Align = text.HorizontalAlign; p.FontStyle = text.StyleName;
                TransformText(p, m, at); break;
            case MTextEntity mt:
                p.Points.Add(m.Map(mt.Position)); p.Text = mt.Value; p.Height = mt.Height; p.Rotation = mt.Rotation; p.Attachment = mt.Attachment; p.FontStyle = mt.StyleName; p.WidthFactor = mt.WidthFactor; p.WrapWidth = mt.Width * Math.Sqrt(m.A*m.A+m.B*m.B);
                TransformText(p, m, mt.Position); break;
            case SolidEntity solid: p.Points = new[] { solid.P1, solid.P2, solid.P3, solid.P4 }.Select(m.Map).ToList(); p.Filled = p.Closed = true; break;
            case HatchEntity hatch:
                p.Contours = hatch.BoundaryLoops.Where(l => l.Count >= 3).Select(loop => loop.Select(m.Map).ToList()).ToList();
                p.Points = p.Contours.SelectMany(c => c).ToList(); p.Filled = hatch.PatternName.Equals("SOLID", StringComparison.OrdinalIgnoreCase);
                p.Patterns = hatch.PatternLines.Select(line =>
                {
                    var origin = m.Map(line.Origin); var direction = m.Map(new(line.Origin.X + Math.Cos(line.Angle), line.Origin.Y + Math.Sin(line.Angle)));
                    var offset = m.Map(new(line.Origin.X + line.Offset.X, line.Origin.Y + line.Offset.Y));
                    return new HatchPatternLine(Math.Atan2(direction.Y - origin.Y, direction.X - origin.X), origin, new(offset.X - origin.X, offset.Y - origin.Y), line.Dashes);
                }).ToList();
                break;
            case SplineEntity spline: p.Points = EvaluateSpline(spline).Select(m.Map).ToList(); p.Closed = spline.Closed; break;
            case DimensionEntity dim: p.Points = new[] { dim.DefPoint1, dim.DefPoint3, dim.DefPoint2 }.Select(m.Map).ToList(); break;
            default: return;
        }
        if (e is CircleEntity circle) p.SnapPoints.Add(m.Map(circle.Center));
        else if (e is ArcEntity arc) { p.SnapPoints.Add(m.Map(arc.Center)); p.SnapPoints.Add(p.Points[0]); p.SnapPoints.Add(p.Points[^1]); }
        else if (e is EllipseEntity ellipse) { p.SnapPoints.Add(m.Map(ellipse.Center)); p.SnapPoints.Add(p.Points[0]); p.SnapPoints.Add(p.Points[^1]); }
        else if (e is PolylineEntity polyline) p.SnapPoints.AddRange(polyline.Points.Select(m.Map));
        else if (e is LineEntity lineSegment) { p.SnapPoints.Add(m.Map(lineSegment.Start)); p.SnapPoints.Add(m.Map(lineSegment.End)); p.SnapPoints.Add(m.Map(new((lineSegment.Start.X+lineSegment.End.X)/2,(lineSegment.Start.Y+lineSegment.End.Y)/2))); }
        else if (e is not HatchEntity && p.Points.Count > 0) { p.SnapPoints.Add(p.Points[0]); p.SnapPoints.Add(p.Points[^1]); }
        AddPrimitive(p);
    }
    public static IEnumerable<Pt2> EvaluateSpline(SplineEntity s)
    {
        if (s.ControlPoints.Count > s.Degree && s.Knots.Count == s.ControlPoints.Count + s.Degree + 1)
        {
            int n = s.ControlPoints.Count - 1, degree = s.Degree;
            int steps = Math.Clamp(n * 12, 32, 4096);
            double start = s.Knots[degree], end = s.Knots[n + 1];
            for (int j = 0; j <= steps; j++)
            {
                double t = start + (end - start) * j / steps;
                int span = n; if (j < steps) for (int k = degree; k <= n; k++) if (t >= s.Knots[k] && t < s.Knots[k + 1]) { span = k; break; }
                var v = new (double x, double y, double w)[degree + 1];
                for (int k = 0; k <= degree; k++) { int i = span - degree + k; double w = i < s.Weights.Count ? s.Weights[i] : 1; v[k] = (s.ControlPoints[i].X * w, s.ControlPoints[i].Y * w, w); }
                for (int r = 1; r <= degree; r++) for (int k = degree; k >= r; k--)
                {
                    int i = span - degree + k; double denom = s.Knots[i + degree - r + 1] - s.Knots[i]; double a = denom == 0 ? 0 : (t - s.Knots[i]) / denom;
                    v[k] = ((1-a)*v[k-1].x+a*v[k].x, (1-a)*v[k-1].y+a*v[k].y, (1-a)*v[k-1].w+a*v[k].w);
                }
                if (Math.Abs(v[degree].w) > 1e-12) yield return new(v[degree].x / v[degree].w, v[degree].y / v[degree].w);
            }
        }
        else foreach (var p in s.FitPoints.Count > 1 ? s.FitPoints : s.ControlPoints) yield return p;
    }
    private static void TransformText(ScenePrimitive p, Affine m, Pt2 at)
    {
        double a = p.Rotation * Math.PI / 180;
        var origin = m.Map(at); var x = m.Map(new(at.X + Math.Cos(a), at.Y + Math.Sin(a))); var y = m.Map(new(at.X - Math.Sin(a), at.Y + Math.Cos(a)));
        double sx = Math.Sqrt(Math.Pow(x.X-origin.X,2)+Math.Pow(x.Y-origin.Y,2)), sy = Math.Sqrt(Math.Pow(y.X-origin.X,2)+Math.Pow(y.Y-origin.Y,2));
        p.Height *= sy; p.WidthFactor *= sy > 0 ? sx / sy : 1; p.Rotation = Math.Atan2(x.Y-origin.Y,x.X-origin.X) * 180 / Math.PI;
    }
    private void AddPrimitive(ScenePrimitive p)
    {
        if (p.Points.Count == 0 || p.Points.Any(x => !double.IsFinite(x.X) || !double.IsFinite(x.Y))) return;
        p.MinX = p.Points.Min(x => x.X); p.MaxX = p.Points.Max(x => x.X); p.MinY = p.Points.Min(x => x.Y); p.MaxY = p.Points.Max(x => x.Y);
        if (p.Text != null) { double extent = p.WrapWidth > 0 ? p.WrapWidth : Math.Max(p.Height, p.Height * p.Text.Split('\n').Max(l => l.Length) * Math.Max(1, p.WidthFactor)); double h = p.Height * (p.Text.Count(c => c == '\n') + 2 + (p.WrapWidth>0 ? p.Text.Length*p.Height*Math.Max(.1,p.WidthFactor)/p.WrapWidth : 0)) * 1.4; p.MinX -= extent; p.MaxX += extent; p.MinY -= h; p.MaxY += h; }
        foreach (var cp in p.Clips) { p.MinX = Math.Max(p.MinX, cp.Min(p => p.X)); p.MaxX = Math.Min(p.MaxX, cp.Max(p => p.X)); p.MinY = Math.Max(p.MinY, cp.Min(p => p.Y)); p.MaxY = Math.Min(p.MaxY, cp.Max(p => p.Y)); }
        if (p.MinX > p.MaxX || p.MinY > p.MaxY) return;
        p.Order = _scene.Count; _scene.Add(p);
    }
    public void Draw(SKCanvas canvas)
    {
        canvas.Clear(_vp.DarkBackground ? new SKColor(25,30,38) : SKColors.White);
        var b = _vp.GetWorldBounds(); var visible = new List<ScenePrimitive>(); Query(_index,b.minX,b.minY,b.maxX,b.maxY,visible); visible.Sort((a,b)=>a.Order.CompareTo(b.Order));
        foreach (var p in visible)
        {
            canvas.Save();
            foreach (var clip in p.Clips) { using var cp = Path(clip, true); canvas.ClipPath(cp, SKClipOperation.Intersect, true); }
            var color = new SKColor(p.Color.r,p.Color.g,p.Color.b); if (!_vp.DarkBackground && color.Red>240&&color.Green>240&&color.Blue>240) color=SKColors.Black;
            _paint.Color=color; _paint.Style=p.Filled?SKPaintStyle.Fill:SKPaintStyle.Stroke; _paint.StrokeWidth=ShowLineweights?(float)Math.Clamp(p.Entity.LineWeight*3.78,1,8):1;
            using var dash = p.Dashes?.Length > 1 ? SKPathEffect.CreateDash(p.Dashes.Select(d => (float)Math.Max(1, d * _vp.Scale)).ToArray(), 0) : null;
            _paint.PathEffect = dash;
            if (p.Text != null) DrawText(canvas,p,color);
            else if (p.Contours != null)
            {
                using var contour = new SKPath { FillType = SKPathFillType.EvenOdd };
                foreach (var loop in p.Contours) { using var part = Path(loop, true); contour.AddPath(part); }
                if (p.Filled) canvas.DrawPath(contour, _paint);
                else DrawPattern(canvas, p, contour);
            }
            else if(p.Points.Count==1) { var q=_vp.WorldToScreen(p.Points[0].X,p.Points[0].Y); canvas.DrawCircle(q,1.5f,_paint); }
            else { using var shape=Path(p.Points,p.Closed);canvas.DrawPath(shape,_paint); }
            canvas.Restore();
            _paint.PathEffect = null;
        }
        LastDrawnCount=visible.Count; LastSkippedCount=_scene.Count-visible.Count;
    }
    private void DrawPattern(SKCanvas canvas, ScenePrimitive p, SKPath contour)
    {
        canvas.Save(); canvas.ClipPath(contour, SKClipOperation.Intersect, true);
        var view = _vp.GetWorldBounds(); double x0 = Math.Max(p.MinX, view.minX), y0 = Math.Max(p.MinY, view.minY), x1 = Math.Min(p.MaxX, view.maxX), y1 = Math.Min(p.MaxY, view.maxY);
        double extent = Math.Sqrt(Math.Pow(x1-x0, 2) + Math.Pow(y1-y0, 2));
        foreach (var line in p.Patterns ?? new())
        {
            double dx = Math.Cos(line.Angle), dy = Math.Sin(line.Angle), nx = -dy, ny = dx;
            double step = line.Offset.X * nx + line.Offset.Y * ny;
            if (Math.Abs(step) * _vp.Scale < 1.2) continue;
            double origin = line.Origin.X * nx + line.Origin.Y * ny;
            var values = new[] { x0*nx+y0*ny, x0*nx+y1*ny, x1*nx+y0*ny, x1*nx+y1*ny };
            double first = (values.Min()-origin)/step, last=(values.Max()-origin)/step;
            if (first > last) (first,last)=(last,first);
            int start=(int)Math.Max(int.MinValue+1, Math.Floor(first)-1), end=(int)Math.Min(int.MaxValue-1,Math.Ceiling(last)+1);
            if ((long)end-start > 4096) continue;
            double cx=(x0+x1)/2, cy=(y0+y1)/2;
            for(int i=start;i<=end;i++)
            {
                double projected=origin+i*step-(cx*nx+cy*ny), px=cx+projected*nx,py=cy+projected*ny;
                canvas.DrawLine(_vp.WorldToScreen(px-dx*extent,py-dy*extent),_vp.WorldToScreen(px+dx*extent,py+dy*extent),_paint);
            }
        }
        canvas.Restore();
    }
    private SKPath Path(List<Pt2> points,bool closed)
    {
        var path=new SKPath(); if(points.Count==0)return path;
        path.MoveTo(_vp.WorldToScreen(points[0].X,points[0].Y)); foreach(var p in points.Skip(1))path.LineTo(_vp.WorldToScreen(p.X,p.Y));if(closed)path.Close();return path;
    }
    private void DrawText(SKCanvas c,ScenePrimitive p,SKColor color)
    {
        double size=p.Height*_vp.Scale;if(size<1||size>20000||string.IsNullOrEmpty(p.Text))return;
        _text.Color=color;_text.TextSize=(float)size;
        string font=_doc.Fonts.GetValueOrDefault(p.FontStyle??"","");string family=System.IO.Path.GetFileNameWithoutExtension(font);
        if(family.Length==0||font.EndsWith(".shx",StringComparison.OrdinalIgnoreCase)||!System.IO.Path.HasExtension(font))family="Microsoft YaHei";
        if(!_fonts.TryGetValue(family,out var face))_fonts[family]=face=SKTypeface.FromFamilyName(family)??SKTypeface.Default;
        _text.Typeface=face;
        var at=_vp.WorldToScreen(p.Points[0].X,p.Points[0].Y);c.Translate(at);c.RotateDegrees(-(float)p.Rotation);c.Scale((float)Math.Max(.01,p.WidthFactor),1);
        var wrapped=new List<string>();
        float limit=(float)(p.WrapWidth*_vp.Scale/Math.Max(.01,p.WidthFactor));
        foreach(string paragraph in p.Text.Split('\n'))
        {
            if(limit<=0||_text.MeasureText(paragraph)<=limit){wrapped.Add(paragraph);continue;}
            var part=new System.Text.StringBuilder();
            foreach(var rune in paragraph.EnumerateRunes()) {string glyph=rune.ToString();if(part.Length>0&&_text.MeasureText(part.ToString()+glyph)>limit){wrapped.Add(part.ToString());part.Clear();}part.Append(glyph);}
            wrapped.Add(part.ToString());
        }
        var lines=wrapped.ToArray();float lineH=(float)size*1.3f;float y=0;
        if(p.Attachment>0) { int row=(p.Attachment-1)/3; y=(float)size-row*lines.Length*lineH/2; }
        for(int i=0;i<lines.Length;i++) {float width=_text.MeasureText(lines[i]);int align=p.Attachment>0?(p.Attachment-1)%3:p.Align;float x=align==1?-width/2:align==2?-width:0;c.DrawText(lines[i],x,y+i*lineH,_text);}
    }
    public HitResult HitTest(double sx,double sy,double tolPx=6)
    {
        var w=_vp.ScreenToWorld(sx,sy);double tol=tolPx/_vp.Scale;var candidates=new List<ScenePrimitive>();Query(_index,w.X-tol,w.Y-tol,w.X+tol,w.Y+tol,candidates);
        foreach(var p in candidates.OrderByDescending(p=>p.Order))
        {
            if(p.Clips.Any(cp=>!Inside(cp,w)))continue;
            bool hit=p.Text!=null?p.Intersects(w.X,w.Y,w.X,w.Y):p.Points.Count==1?Distance(w,p.Points[0])<=tol:false;
            for(int i=1;!hit&&i<p.Points.Count;i++)hit=Segment(w,p.Points[i-1],p.Points[i])<=tol;
            if(!hit&&p.Closed)hit=Segment(w,p.Points[^1],p.Points[0])<=tol||p.Filled&&Inside(p.Points,w);
            if(hit)return new(){Entity=p.Entity,TopEntity=p.TopEntity,Layer=p.Layer,WorldX=w.X,WorldY=w.Y,ScreenX=sx,ScreenY=sy};
        }
        return null;
    }
    public Pt2 Snap(double sx,double sy)
    {
        var w=_vp.ScreenToWorld(sx,sy);double tolerance=10/_vp.Scale,best=tolerance;var found=w;var list=new List<ScenePrimitive>();Query(_index,w.X-tolerance,w.Y-tolerance,w.X+tolerance,w.Y+tolerance,list);
        foreach(var p in list)foreach(var point in p.SnapPoints) {if(p.Clips.Any(cp=>!Inside(cp,point)))continue;double d=Distance(point,w);if(d<best){best=d;found=point;}}return found;
    }
    private static double Distance(Pt2 a,Pt2 b)=>Math.Sqrt(Math.Pow(a.X-b.X,2)+Math.Pow(a.Y-b.Y,2));
    private static double Segment(Pt2 p,Pt2 a,Pt2 b){double dx=b.X-a.X,dy=b.Y-a.Y,l=dx*dx+dy*dy;if(l==0)return Distance(p,a);double t=Math.Clamp(((p.X-a.X)*dx+(p.Y-a.Y)*dy)/l,0,1);return Distance(p,new(a.X+t*dx,a.Y+t*dy));}
    private static bool Inside(List<Pt2> points,Pt2 p){bool result=false;for(int i=0,j=points.Count-1;i<points.Count;j=i++)if((points[i].Y>p.Y)!=(points[j].Y>p.Y)&&p.X<(points[j].X-points[i].X)*(p.Y-points[i].Y)/(points[j].Y-points[i].Y)+points[i].X)result=!result;return result;}
    public void Dispose(){_paint.Dispose();_text.Dispose();foreach(var f in _fonts.Values)f.Dispose();}
}



