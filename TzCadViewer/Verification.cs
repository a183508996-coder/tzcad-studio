using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using SkiaSharp;
using TzCadViewer.Conversion;
using TzCadViewer.Dxf;
using TzCadViewer.Rendering;

namespace TzCadViewer;

public static class Verification
{
    public static async Task<int> RunAsync(string[] args)
    {
        if (args.Length < 2) { Console.Error.WriteLine("--verify <sample directory> <output directory>"); return 2; }
        Directory.CreateDirectory(args[1]);
        var results = new List<object>(); int failures = 0;
        try { GeometryRegression(); }
        catch (Exception ex) { failures++; results.Add(new { test = "geometry-regression", error = ex.Message }); }
        foreach (string file in Directory.EnumerateFiles(args[0]).Where(f => Path.GetExtension(f).Equals(".dwg", StringComparison.OrdinalIgnoreCase)).Order())
        {
            var sw = Stopwatch.StartNew();
            try
            {
                string hash = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(file)));
                var doc = await DrawingLoader.LoadAsync(file);
                double loadMs = sw.Elapsed.TotalMilliseconds;
                var vp = new Viewport { ControlSize = new(2400, 1600) };
                using var renderer = new CadRenderer(doc, vp);
                vp.FitTo(doc);
                using var surface = SKSurface.Create(new SKImageInfo(2400, 1600));
                double before = sw.Elapsed.TotalMilliseconds; renderer.Draw(surface.Canvas);
                double renderMs = sw.Elapsed.TotalMilliseconds - before;
                string stem = Path.GetFileNameWithoutExtension(file);
                using (var image = surface.Snapshot()) using (var png = image.Encode(SKEncodedImageFormat.Png, 100)) using (var stream = File.Create(Path.Combine(args[1], stem + ".png"))) png.SaveTo(stream);
                bool retained = doc.Entities.Count == doc.SourceEntityCount && doc.SourceModelHandles.SetEquals(doc.Entities.Select(e => e.Handle));
                bool unchanged = hash == Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(file)));
                if (!retained || !unchanged || renderer.Scene.Count == 0) failures++;
                if (Path.GetFileName(file).StartsWith("E-2#"))
                {
                    if (doc.RecoveredTables < 2 || !renderer.Scene.Any(p => p.TopEntity.Handle == "21EC4" && p.Text?.Contains("负荷计算表") == true)) { failures++; throw new Exception("E-2 负荷计算表回归失败。"); }
                    vp.Scale = Math.Min(2400.0 / 6000, 1600.0 / 6500); vp.CenterOn(-1000, 277750);
                    renderer.Draw(surface.Canvas);
                    using var crop = surface.Snapshot(); using var data = crop.Encode(SKEncodedImageFormat.Png, 100); using var output = File.Create(Path.Combine(args[1], "E-2-table-recovered.png")); data.SaveTo(output);
                }
                var row = new { file, doc.SourceEntityCount, retainedEntities = doc.Entities.Count, retainedAllModelHandles = retained, doc.RecoveredTables, sourceUnchanged = unchanged, doc.DwgVersion, primitives = renderer.Scene.Count, unresolved = doc.Issues.Count(i => i.Severity == "缺失"), loadMs, firstRenderMs = renderMs, extremes = renderer.Scene.OrderBy(p => p.MinY).Take(4).Concat(renderer.Scene.OrderBy(p => p.MinX).Take(4)).Select(p => new { p.TopEntity.Handle, p.TopEntity.SourceType, p.Layer, p.MinX, p.MinY, p.MaxX, p.MaxY }), completeTianzhengCompatibility = doc.Issues.Count == 0, issues = doc.Issues };
                results.Add(row);
                File.WriteAllText(Path.Combine(args[1], stem + ".json"), JsonSerializer.Serialize(row, new JsonSerializerOptions { WriteIndented = true }));
                Console.WriteLine($"{Path.GetFileName(file)}: entities={doc.Entities.Count}, tables={doc.RecoveredTables}, primitives={renderer.Scene.Count}, missing={doc.Issues.Count(i=>i.Severity=="缺失")}, load={loadMs:0}ms");
            }
            catch (Exception ex) { failures++; results.Add(new { file, error = ex.ToString() }); Console.Error.WriteLine(ex); }
        }
        File.WriteAllText(Path.Combine(args[1], "regression-results.json"), JsonSerializer.Serialize(new { structuralFailures = failures, caution = "Structural regression passing does not imply complete Tianzheng compatibility; unresolved objects and display approximations are listed per file.", results }, new JsonSerializerOptions { WriteIndented = true }));
        return failures == 0 ? 0 : 1;
    }

    private static void GeometryRegression()
    {
        var bowtie = new[] { new Pt2(0, 0), new Pt2(10, 10), new Pt2(0, 10), new Pt2(10, 0) };
        if (Math.Abs(PolygonTools.Area(bowtie) - 50) > 1e-6) throw new Exception("自交面积计算失败");
        var offset = PolygonTools.Offset(new[] { new Pt2(0, 0), new Pt2(10, 0), new Pt2(10, 10), new Pt2(0, 10) }, 2);
        if (offset.Count == 0 || PolygonTools.Area(offset[0]) < 180) throw new Exception("闭合轮廓偏移失败");
        var doc = new CadDocument(); doc.Layers["设备"] = new() { Name = "设备", ColorIndex = 1 };
        doc.Blocks["inner"] = new() { new LineEntity { Start = new(0, 0), End = new(10, 0), Layer = "0", ColorIndex = 0 } };
        doc.Blocks["outer"] = new() { new InsertEntity { BlockName = "inner", Position = new(5, 0), Rotation = 90 } };
        doc.Entities.Add(new InsertEntity { BlockName = "outer", Position = new(100, 200), XScale = 2, YScale = 3, Layer = "设备", ColorIndex = 1 });
        var vp = new Viewport { ControlSize = new(800, 600) }; using var r = new CadRenderer(doc, vp);
        if (r.Scene.Count != 1 || Math.Abs(r.Scene[0].Points[0].X - 110) > 1e-8 || Math.Abs(r.Scene[0].Points[1].Y - 230) > 1e-8 || r.Scene[0].Layer != "设备" || r.Scene[0].Color.r != 255) throw new Exception("嵌套变换/随块颜色/图层继承失败");
        vp.FitTo(doc); var p = vp.WorldToScreen(110, 215); if (r.HitTest(p.X, p.Y) == null) throw new Exception("嵌套块拾取失败");
        var before = vp.ScreenToWorld(130, 240); vp.ZoomAt(130, 240, 2.3); var after = vp.ScreenToWorld(130, 240); if (Math.Abs(before.X-after.X)>1e-8 || Math.Abs(before.Y-after.Y)>1e-8) throw new Exception("鼠标中心缩放漂移");
        doc.Layers["设备"].IsOff = true; using var s = SKSurface.Create(new SKImageInfo(800,600)); r.Draw(s.Canvas); if (r.LastDrawnCount != 0) throw new Exception("父图层关闭仍绘制块内容");
        var clipped = new CadDocument(); clipped.Blocks["b"] = new() { new LineEntity { Start = new(0, 1), End = new(10, 1) } };
        clipped.Entities.Add(new InsertEntity { BlockName = "b", Clip = new() { new(0, 0), new(3, 2) } });
        using var cr = new CadRenderer(clipped, vp);
        if (cr.Scene.Count != 1 || Math.Abs(cr.Scene[0].MaxX - 3) > 1e-8) throw new Exception("块裁剪范围失败");
        var proxyIssues = new List<ImportIssue>();
        if (ProxyGraphics.Decode(Convert.FromHexString("0800000000000000"), proxyIssues, "1", "0").Count != 0) throw new Exception("空代理误生成了几何");
        using var bytes = new MemoryStream();
        using (var writer = new BinaryWriter(bytes, System.Text.Encoding.UTF8, true))
        { writer.Write(68u); writer.Write(1u); writer.Write(60u); writer.Write(6u); writer.Write(2u); foreach(double n in new[]{1d,2d,0d,5d,8d,0d})writer.Write(n); }
        var graphics = ProxyGraphics.Decode(bytes.ToArray(), proxyIssues, "1", "0");
        if (graphics.Count != 1 || graphics[0] is not PolylineEntity pp || pp.Points.Count != 2 || pp.Points[1].Y != 8) throw new Exception("代理多段线解码失败");
        var circles = new CadDocument(); circles.Entities.Add(new CircleEntity { Center = new(100,200), Radius = 10 });
        var cv = new Viewport { Scale = 10, ControlSize = new(800,600) }; cv.CenterOn(100,200);
        using var circleRenderer = new CadRenderer(circles,cv);
        var centerScreen = cv.WorldToScreen(100.2,200.1);var snapped = circleRenderer.Snap(centerScreen.X,centerScreen.Y);
        if (Math.Abs(snapped.X-100)>1e-8 || Math.Abs(snapped.Y-200)>1e-8) throw new Exception("圆心捕捉失败");
        var sampleScreen = cv.WorldToScreen(110.1,200.1);var free = cv.ScreenToWorld(sampleScreen.X,sampleScreen.Y);var noSampleSnap = circleRenderer.Snap(sampleScreen.X,sampleScreen.Y);
        if (Math.Abs(free.X-noSampleSnap.X)>1e-8||Math.Abs(free.Y-noSampleSnap.Y)>1e-8)throw new Exception("错误吸附到曲线离散采样点");
        var reviewDoc = new CadDocument { SourceFile="a.dwg", SourceSha256="original", Units="毫米" };
        var review = ReviewStore.Save(reviewDoc,new()); if(ReviewStore.Load(reviewDoc,review).Count!=0)throw new Exception("批注读取失败");
        reviewDoc.SourceSha256="changed";bool rejected=false;try{ReviewStore.Load(reviewDoc,review);}catch(InvalidDataException){rejected=true;}if(!rejected)throw new Exception("原图变化后仍接受旧批注");
    }
}

