using Clipper2Lib;
using TzCadViewer.Dxf;

namespace TzCadViewer.Rendering;

public static class PolygonTools
{
    public static double Area(IReadOnlyList<Pt2> points)
    {
        if (points.Count < 3) return 0;
        var origin = points[0];
        var polygon = new PathD(points.Select(p => new PointD(p.X - origin.X, p.Y - origin.Y)));
        return Math.Abs(Clipper.Area(Clipper.Union(new PathsD { polygon }, new PathsD(), FillRule.EvenOdd, 6)));
    }
    public static List<List<Pt2>> Offset(IReadOnlyList<Pt2> points, double distance)
    {
        if (points.Count < 3 || !double.IsFinite(distance)) return new();
        var origin = points[0];
        var polygon = new PathD(points.Select(p => new PointD(p.X - origin.X, p.Y - origin.Y)));
        return Clipper.InflatePaths(new PathsD { polygon }, distance, JoinType.Round, EndType.Polygon, 2, 6)
            .Select(path => path.Select(p => new Pt2(p.x + origin.X, p.y + origin.Y)).ToList()).ToList();
    }
}

