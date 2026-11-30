using System;
using System.Collections.Generic;

namespace TzCadViewer.Dxf
{
    /// <summary>AutoCAD ACI 颜色索引 → RGB。1-255 为索引色，256=随层，0=随块。</summary>
    public static class AciColor
    {
        // 前 9 个标准色
        private static readonly int[][] Palette =
        {
            new[]{0,0,0},       // 0 随块(占位)
            new[]{255,0,0},     // 1 红
            new[]{255,255,0},   // 2 黄
            new[]{0,255,0},     // 3 绿
            new[]{0,255,255},   // 4 青
            new[]{0,0,255},     // 5 蓝
            new[]{255,0,255},   // 6 洋红
            new[]{255,255,255}, // 7 白/黑
            new[]{128,128,128}, // 8 灰
            new[]{192,192,192}  // 9 浅灰
        };

        public static (byte r, byte g, byte b) FromIndex(int index)
        {
            if (index >= 1 && index <= 9)
            {
                var c = Palette[index];
                return ((byte)c[0], (byte)c[1], (byte)c[2]);
            }
            if (index == 7 || index == 256) return (255, 255, 255);
            if (index <= 0) return (255, 255, 255);

            // 10-249: 色调环，250-255: 灰度
            if (index >= 250 && index <= 255)
            {
                int g = new[] { 51, 80, 105, 130, 190, 255 }[index - 250];
                return ((byte)g, (byte)g, (byte)g);
            }
            // 简化色环映射
            int i = Math.Clamp(index, 10, 249) - 10;
            double hue = (i / 10) / 4.0, saturation = i % 2 == 0 ? 1 : .5;
            double v = new[] { 255, 165, 127, 76, 38 }[(i % 10) / 2];
            double f = hue - Math.Floor(hue), p = v * (1 - saturation), q = v * (1 - saturation * f), t = v * (1 - saturation * (1 - f));
            var rgb = ((int)hue % 6) switch { 0 => (v, t, p), 1 => (q, v, p), 2 => (p, v, t), 3 => (p, q, v), 4 => (t, p, v), _ => (v, p, q) };
            return ((byte)rgb.Item1, (byte)rgb.Item2, (byte)rgb.Item3);
        }

        public static (byte r, byte g, byte b) FromTrueColor(int rgb)
        {
            return ((byte)((rgb >> 16) & 0xFF), (byte)((rgb >> 8) & 0xFF), (byte)(rgb & 0xFF));
        }
    }

    /// <summary>图层信息</summary>
    public class LayerInfo
    {
        public string Name { get; set; } = "0";
        public bool IsOff { get; set; } = false;        // 组码 290 / 70 位标志
        public bool IsFrozen { get; set; } = false;     // 冻结
        public bool IsLocked { get; set; } = false;
        public int ColorIndex { get; set; } = 7;
        public int TrueColor { get; set; } = -1;        // -1 表示未设置真彩色
        public string LineType { get; set; } = "CONTINUOUS";

        public bool Visible => !IsOff && !IsFrozen;

        public (byte r, byte g, byte b) GetColor()
        {
            return TrueColor >= 0 ? AciColor.FromTrueColor(TrueColor) : AciColor.FromIndex(ColorIndex);
        }

        public override string ToString() => Name;
    }

    public enum EntityKind
    {
        Line, Polyline, Circle, Arc, Ellipse, Point,
        Text, MText, Insert, Solid, Hatch, Spline, Dimension, Unknown
    }

    /// <summary>实体基类。坐标均为世界坐标(Y 向上，DXF 原生)。</summary>
    public abstract class CadEntity
    {
        public EntityKind Kind { get; protected set; }
        public string Layer { get; set; } = "0";
        public string Handle { get; set; } = "";
        public int ColorIndex { get; set; } = 256;      // 256=随层
        public int TrueColor { get; set; } = -1;
        public double LineWeight { get; set; } = 0.0;   // mm, 0=默认
        public double LineTypeScale { get; set; } = 1.0;
        public string LineTypeName { get; set; } = "BYLAYER";
        public bool IsProxy { get; set; } = false;      // 是否来自代理图形(天正)
        public bool Invisible { get; set; }
        public string SourceType { get; set; } = "";
        public bool AttributeConstant { get; set; }
        public double[] Ocs;

        public (byte r, byte g, byte b) ResolveColor(CadDocument doc)
        {
            if (TrueColor >= 0) return AciColor.FromTrueColor(TrueColor);
            if (ColorIndex > 0 && ColorIndex < 256) return AciColor.FromIndex(ColorIndex);
            // 随层
            if (doc != null && doc.Layers.TryGetValue(Layer, out var lay)) return lay.GetColor();
            return (255, 255, 255);
        }
    }

    public struct Pt2
    {
        public double X, Y;
        public Pt2(double x, double y) { X = x; Y = y; }
        public override string ToString() => $"({X:F3},{Y:F3})";
    }

    public class LineEntity : CadEntity
    {
        public Pt2 Start, End;
        public LineEntity() { Kind = EntityKind.Line; }
    }

    public class PolylineEntity : CadEntity
    {
        public List<Pt2> Points = new List<Pt2>();
        public bool Closed { get; set; }
        public bool HasBulges { get; set; }             // 含圆弧段(组码42)
        public List<double> Bulges = new List<double>();
        public PolylineEntity() { Kind = EntityKind.Polyline; }
    }

    public class CircleEntity : CadEntity
    {
        public Pt2 Center;
        public double Radius;
        public CircleEntity() { Kind = EntityKind.Circle; }
    }

    public class ArcEntity : CadEntity
    {
        public Pt2 Center;
        public double Radius;
        public double StartAngle;   // 度
        public double EndAngle;     // 度
        public ArcEntity() { Kind = EntityKind.Arc; }
    }

    public class EllipseEntity : CadEntity
    {
        public Pt2 Center;
        public Pt2 MajorAxis;       // 相对向量
        public double Ratio;        // 短轴/长轴
        public double StartParam;   // 弧度
        public double EndParam;     // 弧度
        public EllipseEntity() { Kind = EntityKind.Ellipse; }
    }

    public class PointEntity : CadEntity
    {
        public Pt2 Location;
        public PointEntity() { Kind = EntityKind.Point; }
    }

    public class TextEntity : CadEntity
    {
        public Pt2 Position;
        public double Height = 2.5;
        public double Rotation;     // 度
        public string Value = "";
        public int HorizontalAlign = 0; // 0 左 1 中 2 右
        public int VerticalAlign = 0;
        public Pt2 AlignPoint;
        public bool HasAlignPoint = false;
        public string StyleName = "Standard";
        public double WidthFactor = 1;
        public TextEntity() { Kind = EntityKind.Text; }
    }

    public class MTextEntity : CadEntity
    {
        public Pt2 Position;
        public double Height = 2.5;
        public double Rotation;
        public string Value = "";
        public double Width = 0;
        public int Attachment = 1;  // 1 左上 ... 组码71
        public string StyleName = "Standard";
        public MTextEntity() { Kind = EntityKind.MText; }
        public double WidthFactor = 1;
    }

    /// <summary>块参照。天正图纸里的门窗/标注常以块形式出现。</summary>
    public class InsertEntity : CadEntity
    {
        public string BlockName = "";
        public Pt2 Position;
        public double XScale = 1, YScale = 1, ZScale = 1;
        public double Rotation;     // 度
        public int ColumnCount = 1, RowCount = 1;
        public double ColumnSpacing = 0, RowSpacing = 0;
        public Pt2 BasePoint;
        public List<CadEntity> Attributes = new();
        public List<Pt2> Clip = new();
        public InsertEntity() { Kind = EntityKind.Insert; }
    }

    public class SolidEntity : CadEntity
    {
        public Pt2 P1, P2, P3, P4;
        public SolidEntity() { Kind = EntityKind.Solid; }
    }

    public class SplineEntity : CadEntity
    {
        public List<Pt2> FitPoints = new List<Pt2>();
        public List<Pt2> ControlPoints = new List<Pt2>();
        public int Degree = 3;
        public bool Closed;
        public List<double> Knots = new();
        public List<double> Weights = new();
        public SplineEntity() { Kind = EntityKind.Spline; }
    }

    public class HatchEntity : CadEntity
    {
        public string PatternName = "SOLID";
        public List<List<Pt2>> BoundaryLoops = new List<List<Pt2>>();
        public List<HatchPatternLine> PatternLines = new();
        public HatchEntity() { Kind = EntityKind.Hatch; }
    }
    public record HatchPatternLine(double Angle, Pt2 Origin, Pt2 Offset, double[] Dashes);

    public class DimensionEntity : CadEntity
    {
        public Pt2 DefPoint1, DefPoint2, DefPoint3;
        public string Text = "";
        public double Measurement = 0;
        public DimensionEntity() { Kind = EntityKind.Dimension; }
    }

    public class UnknownEntity : CadEntity
    {
        public string DxfType = "";
        public List<CadEntity> Graphics = new();
        public UnknownEntity() { Kind = EntityKind.Unknown; }
    }

    /// <summary>图纸文档模型</summary>
    public class CadDocument
    {
        public Dictionary<string, LayerInfo> Layers = new Dictionary<string, LayerInfo>(StringComparer.OrdinalIgnoreCase);
        public List<CadEntity> Entities = new List<CadEntity>();
        public Dictionary<string, List<CadEntity>> Blocks = new Dictionary<string, List<CadEntity>>(StringComparer.OrdinalIgnoreCase);
        public double MinX = double.MaxValue, MinY = double.MaxValue;
        public double MaxX = double.MinValue, MaxY = double.MinValue;
        public string SourceFile = "";
        public string DwgVersion = "";
        public int ProxyEntityCount = 0;
        public int RecoveredTables;
        public int SourceEntityCount;
        public HashSet<string> SourceModelHandles = new(StringComparer.OrdinalIgnoreCase);
        public string Units = "图纸单位";
        public double MeasurementScale = 1;
        public string MeasurementUnit => Units;
        public bool HasKnownUnits => Units != "图纸单位" && double.IsFinite(MeasurementScale) && MeasurementScale > 0;
        public string SourceSha256 = "";
        public List<ImportIssue> Issues = new();
        public List<ImportIssue> AllIssues;
        public Dictionary<string, string> Fonts = new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<string, double[]> LineTypes = new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<string, List<CadEntity>> Spaces = new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<string, string> BlockNames = new();

        public bool HasExtents => MinX < MaxX && MinY < MaxY;

        public void UpdateExtents(double x, double y)
        {
            if (double.IsNaN(x) || double.IsNaN(y) || double.IsInfinity(x) || double.IsInfinity(y)) return;
            if (x < MinX) MinX = x;
            if (y < MinY) MinY = y;
            if (x > MaxX) MaxX = x;
            if (y > MaxY) MaxY = y;
        }

        public void RecalcExtents()
        {
            MinX = MinY = double.MaxValue;
            MaxX = MaxY = double.MinValue;
            foreach (var e in Entities) UpdateEntityExtents(e);
            if (!HasExtents) { MinX = MinY = 0; MaxX = MaxY = 1; }
        }

        private void UpdateEntityExtents(CadEntity e)
        {
            switch (e)
            {
                case LineEntity l: UpdateExtents(l.Start.X, l.Start.Y); UpdateExtents(l.End.X, l.End.Y); break;
                case PolylineEntity p:
                    foreach (var pt in p.Points) UpdateExtents(pt.X, pt.Y);
                    break;
                case CircleEntity c:
                    UpdateExtents(c.Center.X - c.Radius, c.Center.Y - c.Radius);
                    UpdateExtents(c.Center.X + c.Radius, c.Center.Y + c.Radius);
                    break;
                case ArcEntity a:
                    UpdateExtents(a.Center.X - a.Radius, a.Center.Y - a.Radius);
                    UpdateExtents(a.Center.X + a.Radius, a.Center.Y + a.Radius);
                    break;
                case EllipseEntity el:
                    double ex = Math.Sqrt(el.MajorAxis.X * el.MajorAxis.X + el.MajorAxis.Y * el.MajorAxis.Y);
                    double ey = ex * el.Ratio;
                    UpdateExtents(el.Center.X - ex - ey, el.Center.Y - ex - ey);
                    UpdateExtents(el.Center.X + ex + ey, el.Center.Y + ex + ey);
                    break;
                case PointEntity pt: UpdateExtents(pt.Location.X, pt.Location.Y); break;
                case TextEntity t: UpdateExtents(t.Position.X, t.Position.Y); break;
                case MTextEntity mt: UpdateExtents(mt.Position.X, mt.Position.Y); break;
                case InsertEntity ins: UpdateExtents(ins.Position.X, ins.Position.Y); break;
                case SolidEntity s:
                    UpdateExtents(s.P1.X, s.P1.Y); UpdateExtents(s.P2.X, s.P2.Y);
                    UpdateExtents(s.P3.X, s.P3.Y); UpdateExtents(s.P4.X, s.P4.Y);
                    break;
                case SplineEntity sp:
                    foreach (var pt in sp.FitPoints) UpdateExtents(pt.X, pt.Y);
                    foreach (var pt in sp.ControlPoints) UpdateExtents(pt.X, pt.Y);
                    break;
                case HatchEntity h:
                    foreach (var loop in h.BoundaryLoops)
                        foreach (var pt in loop) UpdateExtents(pt.X, pt.Y);
                    break;
                case DimensionEntity d:
                    UpdateExtents(d.DefPoint1.X, d.DefPoint1.Y);
                    UpdateExtents(d.DefPoint2.X, d.DefPoint2.Y);
                    UpdateExtents(d.DefPoint3.X, d.DefPoint3.Y);
                    break;
            }
        }
    }
}
