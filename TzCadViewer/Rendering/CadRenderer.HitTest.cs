using TzCadViewer.Dxf;
namespace TzCadViewer.Rendering;
public sealed class HitResult
{
    public CadEntity Entity, TopEntity;
    public double WorldX, WorldY, ScreenX, ScreenY;
    public string Layer;
    public string LayerName => Layer ?? TopEntity?.Layer ?? Entity?.Layer ?? "0";
}
