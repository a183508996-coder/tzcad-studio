using System;
using System.Drawing;
using SkiaSharp;
using TzCadViewer.Dxf;

namespace TzCadViewer.Rendering
{
    /// <summary>
    /// 视图变换：世界坐标(Y向上) ↔ 屏幕坐标(Y向下)。
    /// scale = 每世界单位对应的屏幕像素数；offset 为屏幕平移像素。
    /// 统一使用 SKPoint，与 SkiaSharp 渲染管线一致。
    /// </summary>
    public class Viewport
    {
        public double Scale = 1.0;
        public double OffsetX = 0.0;
        public double OffsetY = 0.0;
        public Size ControlSize = new Size(1, 1);
        public bool DarkBackground = true;

        public void FitTo(CadDocument doc, int marginPx = 40)
        {
            if (doc == null || !doc.HasExtents) return;

            // 使用渲染几何的完整边界，不按分位数裁掉合法图元。


            var (minX, minY, maxX, maxY) = (doc.MinX, doc.MinY, doc.MaxX, doc.MaxY);
            double w = Math.Max(maxX - minX, 1e-6);
            double h = Math.Max(maxY - minY, 1e-6);
            double availW = Math.Max(ControlSize.Width - marginPx * 2, 1);
            double availH = Math.Max(ControlSize.Height - marginPx * 2, 1);
            Scale = Math.Min(availW / w, availH / h);
            if (Scale <= 0 || double.IsInfinity(Scale) || double.IsNaN(Scale)) Scale = 1;

            CenterOn((minX + maxX) / 2.0, (minY + maxY) / 2.0);
        }

        public void CenterOn(double worldX, double worldY)
        {
            OffsetX = ControlSize.Width / 2.0 - worldX * Scale;
            OffsetY = ControlSize.Height / 2.0 + worldY * Scale; // Y 翻转
        }

        /// <summary>
        /// 可选的额外坐标变换（块参照用）：先变换世界坐标再做视口投影。
        /// 用于在块内实体上施加 scale/rotation/translation，避免用 canvas.Scale 放大线宽。
        /// 返回 (x,y) 已经是最终世界坐标。null 表示不变换。
        /// </summary>
        public Func<double, double, (double x, double y)> Transform = null;

        public SKPoint WorldToScreen(double x, double y)
        {
            if (Transform != null) (x, y) = Transform(x, y);
            return new SKPoint(
                (float)(x * Scale + OffsetX),
                (float)(-y * Scale + OffsetY));
        }

        public Pt2 ScreenToWorld(double sx, double sy)
        {
            return new Pt2(
                (sx - OffsetX) / Scale,
                -(sy - OffsetY) / Scale);
        }

        /// <summary>以屏幕某点为中心缩放，保持该点下的世界坐标不动。</summary>
        public void ZoomAt(double screenX, double screenY, double factor)
        {
            var worldBefore = ScreenToWorld(screenX, screenY);
            Scale *= factor;
            Scale = Math.Max(1e-9, Math.Min(Scale, 1e9));
            OffsetX = screenX - worldBefore.X * Scale;
            OffsetY = screenY + worldBefore.Y * Scale;
        }

        public void Pan(double dxScreen, double dyScreen)
        {
            OffsetX += dxScreen;
            OffsetY += dyScreen;
        }

        /// <summary>视图范围对应的世界矩形，用于视口裁剪。</summary>
        public (double minX, double minY, double maxX, double maxY) GetWorldBounds()
        {
            var a = ScreenToWorld(0, 0);
            var b = ScreenToWorld(ControlSize.Width, ControlSize.Height);
            return (Math.Min(a.X, b.X), Math.Min(a.Y, b.Y), Math.Max(a.X, b.X), Math.Max(a.Y, b.Y));
        }
    }
}


