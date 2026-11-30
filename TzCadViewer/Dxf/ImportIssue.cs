namespace TzCadViewer.Dxf;

public record ImportIssue(string Severity, string Type, string Handle, string Layer, string Message);
