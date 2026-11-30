using System.Text.Json;
using TzCadViewer.Dxf;

namespace TzCadViewer;

public static class ReviewStore
{
    public static string Space(CadDocument doc) => doc.Spaces.FirstOrDefault(s => ReferenceEquals(s.Value, doc.Entities)).Key ?? "模型";
    public static string Save(CadDocument doc, List<MainForm.ReviewMark> marks) => JsonSerializer.Serialize(new
    {
        Schema = 2, Source = doc.SourceFile, SourceSha256 = doc.SourceSha256, Space = Space(doc),
        Units = doc.Units, Scale = doc.MeasurementScale, Marks = marks
    }, new JsonSerializerOptions { WriteIndented = true });

    public static List<MainForm.ReviewMark> Load(CadDocument doc, string json)
    {
        using var data = JsonDocument.Parse(json); var root = data.RootElement;
        if (!root.TryGetProperty("SourceSha256", out var hash) || string.IsNullOrEmpty(doc.SourceSha256) || hash.GetString() != doc.SourceSha256)
            throw new InvalidDataException("批注与当前图纸内容不匹配，或属于未记录原图指纹的旧批注；请核对原图，避免套用错误位置。");
        if (root.GetProperty("Space").GetString() != Space(doc)) throw new InvalidDataException("批注属于另一个模型/布局，请切换后加载。");
        if (root.GetProperty("Units").GetString() != doc.Units || root.GetProperty("Scale").GetDouble() != doc.MeasurementScale)
            throw new InvalidDataException("批注的测量单位/比例与当前设置不一致，请先核对并设置。");
        var marks = root.GetProperty("Marks").Deserialize<List<MainForm.ReviewMark>>() ?? throw new InvalidDataException("批注内容为空。");
        if (marks.Any(m => m.Points == null || m.Points.Any(p => p == null || p.Length != 2 || p.Any(x => !double.IsFinite(x)))))
            throw new InvalidDataException("批注坐标无效。");
        return marks;
    }
}
