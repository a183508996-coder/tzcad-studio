using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using TzCadViewer.Dxf;

namespace TzCadViewer.Conversion;

public static class DrawingLoader
{
    public static async Task<CadDocument> LoadAsync(string path, CancellationToken token = default)
    {
        if (Path.GetExtension(path).Equals(".dxf", StringComparison.OrdinalIgnoreCase))
            return await Task.Run(() => { token.ThrowIfCancellationRequested(); var doc = DxfParser.Parse(path); doc.SourceFile = path; doc.SourceSha256 = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(path))); return doc; }, token);
        if (!Path.GetExtension(path).Equals(".dwg", StringComparison.OrdinalIgnoreCase))
            throw new InvalidDataException("请选择 DWG 或 ASCII DXF 图纸。");
        var exe = Path.Combine(DwgConverter.ResolveToolDir(), "dwgread.exe");
        if (!File.Exists(exe)) throw new FileNotFoundException("缺少 LibreDWG dwgread.exe，请放在程序的 libredwg 目录。", exe);
        var cache = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "TzCAD", "Cache");
        Directory.CreateDirectory(cache);
        await using var input = File.OpenRead(path);
        string key = Convert.ToHexString(await SHA256.HashDataAsync(input, token));
        var tool = new FileInfo(exe);
        string cached = Path.Combine(cache, $"{key}-{tool.Length}-{tool.LastWriteTimeUtc.Ticks}-v21.json");
        if (!File.Exists(cached))
        {
            string temp = cached + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try
            {
                var psi = new ProcessStartInfo(exe) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true };
                foreach (var a in new[] { "-O", "JSON", "-o", temp, Path.GetFullPath(path) }) psi.ArgumentList.Add(a);
                using var proc = Process.Start(psi) ?? throw new IOException("无法启动 DWG 读取器。");
                var stderr = proc.StandardError.ReadToEndAsync(token);
                var stdout = proc.StandardOutput.ReadToEndAsync(token);
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
                timeout.CancelAfter(TimeSpan.FromMinutes(2));
                try { await proc.WaitForExitAsync(timeout.Token); }
                catch { if (!proc.HasExited) proc.Kill(true); throw; }
                string errors = await stderr; await stdout;
                if (!File.Exists(temp) || new FileInfo(temp).Length == 0 || proc.ExitCode >= 128)
                    throw new InvalidDataException("DWG 读取失败：" + errors[..Math.Min(errors.Length, 1500)]);
                token.ThrowIfCancellationRequested();
                File.Move(temp, cached, true);
                File.WriteAllText(cached + ".log.json", JsonSerializer.Serialize(new { proc.ExitCode, Stderr = errors }));
            }
            finally { if (File.Exists(temp)) File.Delete(temp); }
        }
        return await Task.Run(() =>
        {
            token.ThrowIfCancellationRequested(); var doc = LibreDwgReader.Read(cached, path); doc.SourceSha256 = key;
            if (File.Exists(cached + ".log.json"))
            {
                using var log = JsonDocument.Parse(File.ReadAllText(cached + ".log.json"));
                string stderr = log.RootElement.GetProperty("Stderr").GetString() ?? "";
                if (log.RootElement.GetProperty("ExitCode").GetInt32() != 0 || stderr.Contains("ERROR", StringComparison.OrdinalIgnoreCase))
                    doc.Issues.Add(new("缺失", "读取器警告", "", "", "读取器报告异常，文件可能仅部分读取：" + stderr[..Math.Min(stderr.Length, 1500)]));
            }
            if (!doc.SourceModelHandles.SetEquals(doc.Entities.Select(e => e.Handle)))
                doc.Issues.Add(new("缺失", "实体记录不完整", "", "", "原模型实体句柄与读取结果不一致，不能据此判断图纸完整。"));
            return doc;
        }, token);
    }
}
