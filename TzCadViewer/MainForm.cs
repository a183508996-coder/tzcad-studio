using System.Diagnostics;
using System.Drawing.Printing;
using System.Text.Json;
using SkiaSharp;
using SkiaSharp.Views.Desktop;
using TzCadViewer.Conversion;
using TzCadViewer.Dxf;
using TzCadViewer.Rendering;

namespace TzCadViewer;

public sealed class MainForm : Form
{
    private readonly SKControl canvas = new() { Dock = DockStyle.Fill, AllowDrop = true };
    private readonly DataGridView layers = new() { Dock = DockStyle.Fill, AllowUserToAddRows = false, RowHeadersVisible = false, AutoSizeColumnsMode = DataGridViewAutoSizeColumnsMode.Fill, BackgroundColor = Color.FromArgb(29,35,45), BorderStyle = BorderStyle.None, SelectionMode = DataGridViewSelectionMode.FullRowSelect };
    private readonly DataGridView issues = new() { Dock = DockStyle.Fill, ReadOnly = true, AllowUserToAddRows = false, RowHeadersVisible = false, AutoSizeColumnsMode = DataGridViewAutoSizeColumnsMode.DisplayedCells, BackgroundColor = Color.FromArgb(29,35,45), BorderStyle = BorderStyle.None };
    private readonly ListView properties = new() { Dock = DockStyle.Fill, View = View.Details, FullRowSelect = true, HeaderStyle = ColumnHeaderStyle.None, BackColor = Color.FromArgb(29,35,45), ForeColor = Color.Gainsboro };
    private readonly TextBox layerFilter = new() { Dock = DockStyle.Top, PlaceholderText = "搜索图层…" };
    private readonly TextBox find = new() { Width = 180, PlaceholderText = "查找文字 / 句柄" };
    private readonly TextBox command = new() { Dock = DockStyle.Fill, PlaceholderText = "命令：DIST / AREA / TEXT / ZOOM E / FIND 文字 / PNG / PDF" };
    private readonly RichTextBox log = new() { Dock = DockStyle.Fill, ReadOnly = true, BackColor = Color.FromArgb(20,25,33), ForeColor = Color.Silver, BorderStyle = BorderStyle.None, Font = new Font("Consolas", 9) };
    private readonly TabControl tabs = new() { Dock = DockStyle.Top, Height = 30 };
    private readonly TabControl rightTabs = new() { Dock = DockStyle.Fill };
    private readonly ToolStripStatusLabel status = new("就绪") { Spring = true, TextAlign = ContentAlignment.MiddleLeft };
    private readonly ToolStripStatusLabel stats = new(), coords = new();
    private readonly ToolStripComboBox spaces = new() { DropDownStyle = ComboBoxStyle.DropDownList, Width = 120 };
    private readonly ToolStripButton snapButton = new("对象捕捉") { CheckOnClick = true, Checked = true };
    private readonly ToolStripButton weightButton = new("线宽") { CheckOnClick = true };
    private readonly Label banner = new() { Dock = DockStyle.Top, Height = 32, TextAlign = ContentAlignment.MiddleLeft, BackColor = Color.FromArgb(80,54,20), ForeColor = Color.FromArgb(255,218,140), Visible = false, Cursor = Cursors.Hand };
    private readonly Dictionary<TabPage, Session> sessions = new();
    private readonly string[] startup;
    private readonly List<string> recent = new();
    private readonly string settingsPath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "TzCAD", "recent.json");
    private Session current;
    private CancellationTokenSource loading;
    private bool refreshing, panning, spaceDown, boxing;
    private Point last, boxStart;
    private Rectangle box;
    private string mode = "选择";
    private readonly List<Pt2> pending = new();
    private Pt2 cursor;
    private int searchIndex; private ScenePrimitive selectedShape;
    private HitResult selectedHit;
    private readonly ContextMenuStrip elementMenu = new();
    private ToolStripMenuItem hideElementLayer, isolateElementLayer;
    private readonly List<string> commands = new();
    private int commandIndex;
    private sealed class Session
    {
        public string File;
        public CadDocument Doc;
        public Viewport View = new();
        public CadRenderer Renderer;
        public List<ReviewMark> Marks = new();
        public Stack<ReviewMark> Redo = new();
        public Stack<(double s,double x,double y)> Views = new();
        public Stack<LayerSnapshot> LayerHistory = new();
    }
    private sealed record LayerSnapshot(Dictionary<string,(bool Off,bool Frozen)> States,string IsolatedLayer);
    public sealed class ReviewMark
    {
        public string Space { get; set; } = "模型"; public string Mode { get; set; }
        public List<double[]> Points { get; set; } = new();
        public string Text { get; set; }
    }
    public MainForm(string[] args)
    {
        startup = args; Text = "TzCAD Studio · 天正图纸工作台"; Width = 1540; Height = 960; MinimumSize = new(1080,720); StartPosition = FormStartPosition.CenterScreen; KeyPreview = true;
        Font = new Font("Microsoft YaHei UI",9); BackColor = Color.FromArgb(23,29,38); ForeColor = Color.Gainsboro;
        try { if(File.Exists(settingsPath))recent.AddRange(JsonSerializer.Deserialize<string[]>(File.ReadAllText(settingsPath))??Array.Empty<string>()); } catch { }
        BuildUi(); Wire();
        Shown += async (_,_) => { foreach(var file in startup.Where(File.Exists))await LoadFile(file); };
        FormClosed += (_,_) => { loading?.Cancel(); foreach(var s in sessions.Values)s.Renderer?.Dispose(); };
    }
    private void BuildUi()
    {
        var menu=new MenuStrip { BackColor=Color.FromArgb(25,31,41),ForeColor=Color.Gainsboro };
        ToolStripMenuItem Menu(string name,params (string,Action)[] items){var m=new ToolStripMenuItem(name);foreach(var (label,action) in items)m.DropDownItems.Add(label,null,(_,_)=>action());return m;}
        menu.Items.Add(Menu("文件",("打开图纸…",Open), ("关闭当前图纸",CloseTab), ("导出 PNG…",()=>Export("png")),("导出矢量 PDF…",()=>Export("pdf")),("打印预览…",Print), ("保存批注…",SaveReview),("加载批注…",LoadReview)));
        var recents=new ToolStripMenuItem("最近打开");foreach(var path in recent.Where(File.Exists).Take(10)){string file=path;recents.DropDownItems.Add(Path.GetFileName(path),null,async (_,_)=>await LoadFile(file));}menu.Items.Add(recents);
        menu.Items.Add(Menu("视图",("全图显示  Home",Fit),("上一视图",PreviousView),("框选缩放",()=>SetMode("框选")),("切换背景",()=>{if(current!=null){current.View.DarkBackground=!current.View.DarkBackground;canvas.Invalidate();}})));
        menu.Items.Add(Menu("工具",("测量单位/比例…",SetMeasurementUnits),("测距  D",()=>SetMode("测距")),("面积  A",()=>SetMode("面积")),("文字批注  T",()=>SetMode("批注")),("闭合轮廓偏移…",OffsetShape),("撤销批注  Ctrl+Z",Undo),("重做批注  Ctrl+Y",Redo),("兼容性清单…",()=>rightTabs.SelectedIndex=1),("导出兼容性报告…",SaveIssues)));
        menu.Items.Add(Menu("帮助",("使用说明",()=>MessageBox.Show(this,"滚轮缩放，中键或空格+左键平移。\n测距点击两点；面积点击多点后双击/Enter完成。Esc退出工具。\n支持多图标签、图层过滤、文字/句柄定位、PNG/PDF、打印和独立批注。\n\n天正空代理对象不能凭空恢复；兼容性面板会列出缺失。SHX替代与近似显示也会明确提示。\n布局显示纸空间实体；模型视口投影尚未实现。","TzCAD Studio"))));
        var tools=new ToolStrip{BackColor=Color.FromArgb(35,43,55),ForeColor=Color.Gainsboro,GripStyle=ToolStripGripStyle.Hidden,Padding=new(8,7,8,7)};
        void Button(string title,Action action){var b=new ToolStripButton(title){DisplayStyle=ToolStripItemDisplayStyle.Text,Padding=new(7,4,7,4)};b.Click+=(_,_)=>action();tools.Items.Add(b);}
        Button("打开",Open);Button("关闭",CloseTab);tools.Items.Add(new ToolStripSeparator());Button("全图",Fit);Button("上一视图",PreviousView);Button("框选",()=>SetMode("框选"));tools.Items.Add(new ToolStripSeparator());Button("关选中层",()=>ChangeSelectedLayer(false));Button("仅此层",()=>ChangeSelectedLayer(true));Button("恢复显隐",RestoreLayerState);tools.Items.Add(new ToolStripSeparator());Button("测距",()=>SetMode("测距"));Button("面积",()=>SetMode("面积"));Button("批注",()=>SetMode("批注"));tools.Items.Add(new ToolStripSeparator());tools.Items.Add(snapButton);tools.Items.Add(weightButton);tools.Items.Add(spaces);tools.Items.Add(new ToolStripSeparator());Button("PNG",()=>Export("png"));Button("PDF",()=>Export("pdf"));tools.Items.Add(new ToolStripControlHost(find){AutoSize=false,Width=185,Height=26});Button("查找下一个",Search);
        var split=new SplitContainer{Dock=DockStyle.Fill,SplitterWidth=5,BackColor=Color.FromArgb(43,51,65)};
        var work=new SplitContainer{Dock=DockStyle.Fill,SplitterWidth=5,BackColor=Color.FromArgb(43,51,65)};
        var left=new Panel{Dock=DockStyle.Fill,BackColor=Color.FromArgb(29,35,45)};
        var layerTools=new FlowLayoutPanel{Dock=DockStyle.Bottom,Height=36,WrapContents=false};
        void LayerButton(string text,Action a){var b=new Button{Text=text,Width=66,Height=28,FlatStyle=FlatStyle.Flat,BackColor=Color.FromArgb(39,48,62),ForeColor=Color.Gainsboro};b.Click+=(_,_)=>a();layerTools.Controls.Add(b);}
        LayerButton("全开",()=>SetLayers(true));LayerButton("全关",()=>SetLayers(false));LayerButton("反选",()=>SetLayers(null));
        layers.Columns.Add(new DataGridViewCheckBoxColumn{Name="Visible",HeaderText="显示",FillWeight=22});layers.Columns.Add("Layer","图层");
        ThemeGrid(layers);ThemeGrid(issues);
        left.Controls.Add(layers);left.Controls.Add(layerFilter);left.Controls.Add(layerTools);split.Panel1.Controls.Add(left);
        var drawArea=new Panel{Dock=DockStyle.Fill};drawArea.Controls.Add(canvas);drawArea.Controls.Add(banner);drawArea.Controls.Add(tabs);work.Panel1.Controls.Add(drawArea);
        properties.Columns.Add("属性",90);properties.Columns.Add("值",200);
        var propTab=new TabPage("属性");propTab.Controls.Add(properties);var issueTab=new TabPage("兼容性");issueTab.Controls.Add(issues);rightTabs.TabPages.AddRange(new[]{propTab,issueTab});work.Panel2.Controls.Add(rightTabs);split.Panel2.Controls.Add(work);
        var bottom=new Panel{Dock=DockStyle.Bottom,Height=112,Padding=new(5),BackColor=Color.FromArgb(20,25,33)};
        var cmdRow=new Panel{Dock=DockStyle.Bottom,Height=30};var cmdLabel=new Label{Text="命令  >",Dock=DockStyle.Left,Width=66,TextAlign=ContentAlignment.MiddleCenter};cmdRow.Controls.Add(command);cmdRow.Controls.Add(cmdLabel);bottom.Controls.Add(log);bottom.Controls.Add(cmdRow);
        var strip=new StatusStrip{BackColor=Color.FromArgb(30,38,50),ForeColor=Color.Silver};strip.Items.AddRange(new ToolStripItem[]{status,stats,coords});
        Controls.Add(split);Controls.Add(bottom);Controls.Add(tools);Controls.Add(menu);Controls.Add(strip);MainMenuStrip=menu;
        Shown+=(_,_)=>{split.SplitterDistance=240;work.SplitterDistance=Math.Max(400,work.Width-310);};
    }
    private static void ThemeGrid(DataGridView grid)
    {
        grid.EnableHeadersVisualStyles=false;grid.ColumnHeadersDefaultCellStyle=new(){BackColor=Color.FromArgb(40,49,63),ForeColor=Color.Silver};grid.DefaultCellStyle=new(){BackColor=Color.FromArgb(29,35,45),ForeColor=Color.Gainsboro,SelectionBackColor=Color.FromArgb(36,83,122),SelectionForeColor=Color.White};grid.GridColor=Color.FromArgb(42,50,63);grid.RowTemplate.Height=27;
    }
    private void Wire()
    {
        tabs.SelectedIndexChanged+=(_,_)=>ActivateTab();layerFilter.TextChanged+=(_,_)=>FilterLayers();banner.Click+=(_,_)=>rightTabs.SelectedIndex=1;
        layers.CurrentCellDirtyStateChanged+=(_,_)=>{if(layers.IsCurrentCellDirty)layers.CommitEdit(DataGridViewDataErrorContexts.Commit);};
        layers.CellMouseDown+=(_,e)=>{if(e.Button==MouseButtons.Right&&e.RowIndex>=0)layers.CurrentCell=layers.Rows[e.RowIndex].Cells[1];};
        layers.CellValueChanged+=(_,e)=>{if(refreshing||e.RowIndex<0||e.ColumnIndex!=0)return;if(layers.Rows[e.RowIndex].Tag is LayerInfo l){l.IsOff=!Convert.ToBoolean(layers.Rows[e.RowIndex].Cells[0].Value);if(!l.IsOff)l.IsFrozen=false;canvas.Invalidate();}};
        var context=new ContextMenuStrip();context.Items.Add("关闭此层",null,(_,_)=>{if(layers.CurrentRow?.Tag is LayerInfo item)ChangeLayer(item.Name,false);});context.Items.Add("仅显示此层",null,(_,_)=>{if(layers.CurrentRow?.Tag is LayerInfo item)ChangeLayer(item.Name,true);});context.Items.Add("恢复上次显隐",null,(_,_)=>RestoreLayerState());context.Items.Add("恢复全部图层",null,(_,_)=>SetLayers(true));layers.ContextMenuStrip=context;
        canvas.PaintSurface+=PaintCanvas;canvas.Resize+=(_,_)=>{if(current!=null)current.View.ControlSize=canvas.Size;};
        canvas.MouseWheel+=(_,e)=>{if(current==null)return;current.View.ZoomAt(e.X,e.Y,e.Delta>0?1.2:1/1.2);canvas.Invalidate();};
        canvas.MouseDown+=MouseDownCanvas;canvas.MouseMove+=MouseMoveCanvas;canvas.MouseUp+=MouseUpCanvas;
        hideElementLayer = new ToolStripMenuItem("关闭此元素所在图层",null,(_,_)=>ChangeSelectedLayer(false));
        isolateElementLayer = new ToolStripMenuItem("仅显示此元素所在图层",null,(_,_)=>ChangeSelectedLayer(true));
        elementMenu.Items.AddRange(new ToolStripItem[]{hideElementLayer,isolateElementLayer,new ToolStripSeparator(),new ToolStripMenuItem("恢复上一次图层显隐",null,(_,_)=>RestoreLayerState())});
        canvas.MouseDoubleClick+=(_,_)=>{if(mode=="面积")FinishMeasure();};
        canvas.DragEnter+=(_,e)=>{if(e.Data.GetDataPresent(DataFormats.FileDrop))e.Effect=DragDropEffects.Copy;};canvas.DragDrop+=async (_,e)=>{foreach(var f in (string[])e.Data.GetData(DataFormats.FileDrop))await LoadFile(f);};
        find.KeyDown+=(_,e)=>{if(e.KeyCode==Keys.Enter){Search();e.SuppressKeyPress=true;}};
        command.KeyDown+=(_,e)=>{if(e.KeyCode==Keys.Enter){string text=command.Text;command.Clear();commands.Add(text);commandIndex=commands.Count;Execute(text);e.SuppressKeyPress=true;}else if(e.KeyCode==Keys.Up&&commands.Count>0){commandIndex=Math.Max(0,commandIndex-1);command.Text=commands[commandIndex];e.SuppressKeyPress=true;}};
        KeyDown+=(_,e)=>{if(e.KeyCode==Keys.Space&&!command.Focused&&!find.Focused&&!layerFilter.Focused){spaceDown=true;e.Handled=true;}if(e.KeyCode==Keys.Escape){loading?.Cancel();SetMode("选择");e.Handled=true;}if(e.Control&&e.KeyCode==Keys.O){Open();e.SuppressKeyPress=true;}if(e.Control&&e.KeyCode==Keys.Z){Undo();e.SuppressKeyPress=true;}if(e.Control&&e.KeyCode==Keys.Y){Redo();e.SuppressKeyPress=true;}if(e.Control&&e.KeyCode==Keys.F){find.Focus();e.SuppressKeyPress=true;}if(!command.Focused&&!find.Focused&&!layerFilter.Focused&&!e.Control){if(e.KeyCode==Keys.Home)Fit();if(e.KeyCode==Keys.D)SetMode("测距");if(e.KeyCode==Keys.A)SetMode("面积");if(e.KeyCode==Keys.T)SetMode("批注");if(e.KeyCode==Keys.Enter&&mode=="面积")FinishMeasure();}};
        KeyUp+=(_,e)=>{if(e.KeyCode==Keys.Space)spaceDown=false;};
        weightButton.CheckedChanged+=(_,_)=>{if(current!=null){current.Renderer.ShowLineweights=weightButton.Checked;canvas.Invalidate();}};
        spaces.SelectedIndexChanged+=(_,_)=>{if(refreshing||current==null||!current.Doc.Spaces.TryGetValue(spaces.Text,out var entities))return;pending.Clear();mode="选择";selectedShape=null;current.Doc.Entities=entities;current.Renderer.Dispose();current.Renderer=new(current.Doc,current.View);Fit();RefreshIssues();};
        issues.CellDoubleClick+=(_,e)=>{if(e.RowIndex<0)return;string handle=issues.Rows[e.RowIndex].Cells["Handle"].Value?.ToString();find.Text=handle;Search();};
    }
    private void Write(string text){log.AppendText($"[{DateTime.Now:HH:mm:ss}] {text}\n");log.SelectionStart=log.TextLength;log.ScrollToCaret();status.Text=text;}
    private async void Open(){using var dlg=new OpenFileDialog{Filter="CAD 图纸|*.dwg;*.dxf",Multiselect=true};if(dlg.ShowDialog(this)==DialogResult.OK)foreach(var f in dlg.FileNames)await LoadFile(f);}
    private async Task LoadFile(string file)
    {
        file=Path.GetFullPath(file);var existing=sessions.FirstOrDefault(kv=>string.Equals(kv.Value.File,file,StringComparison.OrdinalIgnoreCase));if(existing.Key!=null){tabs.SelectedTab=existing.Key;return;}
        loading?.Cancel();loading?.Dispose();var cts=new CancellationTokenSource();loading=cts;Write("读取中，可按 Esc 取消："+Path.GetFileName(file));UseWaitCursor=true;
        var sw=Stopwatch.StartNew();Session session=null;
        try
        {
            var doc=await DrawingLoader.LoadAsync(file,cts.Token);cts.Token.ThrowIfCancellationRequested();
            session=new(){File=file,Doc=doc};session.View.ControlSize=canvas.Size;
            session.Renderer=await Task.Run(()=>new CadRenderer(doc,session.View),cts.Token);cts.Token.ThrowIfCancellationRequested();
            session.View.FitTo(doc);
            var tab=new TabPage(Path.GetFileName(file));sessions[tab]=session;tabs.TabPages.Add(tab);tabs.SelectedTab=tab;ActivateTab();
            recent.RemoveAll(p=>string.Equals(p,file,StringComparison.OrdinalIgnoreCase));recent.Insert(0,file);Directory.CreateDirectory(Path.GetDirectoryName(settingsPath));File.WriteAllText(settingsPath,JsonSerializer.Serialize(recent.Take(12)));
            Write($"已打开 {Path.GetFileName(file)} · {doc.Entities.Count:N0} 个模型实体 · 表格缓存恢复 {doc.RecoveredTables} · {sw.Elapsed.TotalSeconds:0.00}s");
        }
        catch(OperationCanceledException){session?.Renderer?.Dispose();Write("已取消读取。");}
        catch(Exception ex){session?.Renderer?.Dispose();Write("读取失败："+ex.Message);MessageBox.Show(this,ex.Message,"读取失败",MessageBoxButtons.OK,MessageBoxIcon.Error);}
        finally {if(ReferenceEquals(loading,cts))UseWaitCursor=false;}
    }
    private void ActivateTab()
    {
        current=tabs.SelectedTab!=null?sessions.GetValueOrDefault(tabs.SelectedTab):null;pending.Clear();mode="选择";refreshing=true;
        spaces.Items.Clear();if(current!=null){foreach(var name in current.Doc.Spaces.Keys)spaces.Items.Add(name);spaces.SelectedItem=current.Doc.Spaces.FirstOrDefault(kv=>ReferenceEquals(kv.Value,current.Doc.Entities)).Key;current.View.ControlSize=canvas.Size;}
        refreshing=false;RefreshLayers();RefreshIssues();ShowProperties(null);canvas.Invalidate();
        Text=current==null?"TzCAD Studio · 天正图纸工作台":Path.GetFileName(current.File)+" — TzCAD Studio";
    }
    private void CloseTab(){if(tabs.SelectedTab is not TabPage page)return;var s=sessions[page];sessions.Remove(page);tabs.TabPages.Remove(page);s.Renderer.Dispose();page.Dispose();ActivateTab();}
    private void RefreshLayers(){refreshing=true;layers.Rows.Clear();if(current!=null)foreach(var l in current.Doc.Layers.Values.OrderBy(l=>l.Name)){int i=layers.Rows.Add(l.Visible,l.Name);layers.Rows[i].Tag=l;}refreshing=false;FilterLayers();}
    private void FilterLayers(){layers.CurrentCell=null;foreach(DataGridViewRow row in layers.Rows)row.Visible=string.IsNullOrWhiteSpace(layerFilter.Text)||((LayerInfo)row.Tag).Name.Contains(layerFilter.Text,StringComparison.OrdinalIgnoreCase);}
    private void RefreshIssues()
    {
        issues.DataSource=null;issues.DataSource=current?.Doc.Issues.ToArray();int missing=current?.Doc.Issues.Count(i=>i.Severity=="缺失")??0;int precision=current?.Doc.Issues.Count(i=>i.Severity=="精度")??0;
        banner.Visible=true;banner.BackColor=missing>0?Color.FromArgb(100,35,30):Color.FromArgb(80,54,20);banner.Text=$"  待核对：{missing} 个缺失 / {precision} 项精度提示"+(current!=null&&!current.Doc.HasKnownUnits?" · 测量单位未设置":"")+" · 点击查看明细";
        if(issues.Columns.Contains("Severity"))issues.Columns["Severity"].HeaderText="级别";if(issues.Columns.Contains("Type"))issues.Columns["Type"].HeaderText="类型";if(issues.Columns.Contains("Handle"))issues.Columns["Handle"].HeaderText="句柄";if(issues.Columns.Contains("Layer"))issues.Columns["Layer"].HeaderText="图层";if(issues.Columns.Contains("Message"))issues.Columns["Message"].HeaderText="说明";
    }
    private void SetLayers(bool? visible){if(current==null)return;current.Renderer.IsolatedLayer=null;foreach(var l in current.Doc.Layers.Values){bool on=visible??!l.Visible;l.IsOff=!on;if(on)l.IsFrozen=false;}RefreshLayers();canvas.Invalidate();}
    private void ShowProperties(HitResult hit)
    {
        selectedHit=hit;
        properties.Items.Clear();void Add(string k,string v)=>properties.Items.Add(new ListViewItem(new[]{k,v}));
        if(current==null){Add("工作台","打开或拖入 DWG / DXF");return;}
        selectedShape = hit == null ? null : current.Renderer.Scene.FirstOrDefault(p=>ReferenceEquals(p.Entity,hit.Entity)&&p.Closed); if(hit==null){Add("文件",Path.GetFileName(current.File));Add("DWG版本",current.Doc.DwgVersion);Add("单位",current.Doc.Units);Add("模型实体",current.Doc.Entities.Count.ToString("N0"));Add("绘制几何",current.Renderer.Scene.Count.ToString("N0"));Add("恢复表格",current.Doc.RecoveredTables.ToString());Add("天正/代理",current.Doc.ProxyEntityCount.ToString());return;}
        Add("类型",hit.Entity.SourceType.Length>0?hit.Entity.SourceType:hit.Entity.Kind.ToString());Add("句柄",hit.TopEntity.Handle);Add("子实体",hit.Entity.Handle);Add("图层",hit.LayerName);Add("坐标",$"{hit.WorldX:0.###}, {hit.WorldY:0.###}");if(hit.Entity is TextEntity t)Add("内容",t.Value);if(hit.Entity is MTextEntity mt)Add("内容",mt.Value);rightTabs.SelectedIndex=0;
        layerFilter.Clear();
        foreach(DataGridViewRow row in layers.Rows)if(row.Tag is LayerInfo layer&&string.Equals(layer.Name,hit.LayerName,StringComparison.OrdinalIgnoreCase)){layers.CurrentCell=row.Cells[1];row.Selected=true;layers.FirstDisplayedScrollingRowIndex=row.Index;break;}
        Write("选中图层："+hit.LayerName+" · 右键可关闭或隔离此层");canvas.Invalidate();
    }
    private void PushView(){if(current!=null)current.Views.Push((current.View.Scale,current.View.OffsetX,current.View.OffsetY));}
    private void Fit(){if(current==null)return;PushView();current.View.ControlSize=canvas.Size;current.View.FitTo(current.Doc);canvas.Invalidate();}
    private void PreviousView(){if(current==null||current.Views.Count==0)return;var v=current.Views.Pop();current.View.Scale=v.s;current.View.OffsetX=v.x;current.View.OffsetY=v.y;canvas.Invalidate();}
    private void FitBounds(double x0,double y0,double x1,double y1){if(current==null)return;PushView();var vp=current.View;vp.Scale=Math.Min(canvas.Width/Math.Max(1,x1-x0),canvas.Height/Math.Max(1,y1-y0))*.8;vp.CenterOn((x0+x1)/2,(y0+y1)/2);canvas.Invalidate();}
    private void SetMode(string tool){if((tool=="测距"||tool=="面积")&&current!=null&&!current.Doc.HasKnownUnits){SetMeasurementUnits();if(!current.Doc.HasKnownUnits)return;}mode=tool;pending.Clear();boxing=false;box=Rectangle.Empty;canvas.Cursor=tool=="选择"?Cursors.Default:Cursors.Cross;Write(tool switch{"测距"=>"测距：点击两点；对象捕捉可在工具栏切换。","面积"=>"面积：点击顶点，双击或 Enter 完成。","批注"=>"文字批注：点击放置位置。","框选"=>"框选缩放：拖动矩形。",_=>"选择 · 滚轮缩放 · 中键或空格+左键平移"});canvas.Invalidate();}
    private void MouseDownCanvas(object sender,MouseEventArgs e)
    {
        canvas.Focus();if(current==null)return;last=e.Location;
        if(e.Button==MouseButtons.Right)
        {
            var hit=current.Renderer.HitTest(e.X,e.Y);if(hit!=null)ShowProperties(hit);
            hideElementLayer.Enabled=isolateElementLayer.Enabled=selectedHit!=null;
            hideElementLayer.Text=selectedHit==null?"先点选元素":"关闭图层：「"+selectedHit.LayerName+"」";
            isolateElementLayer.Text=selectedHit==null?"先点选元素":"仅显示图层：「"+selectedHit.LayerName+"」";
            elementMenu.Show(canvas,e.Location);return;
        }
        if(e.Button==MouseButtons.Middle||e.Button==MouseButtons.Left&&spaceDown){PushView();panning=true;canvas.Capture=true;return;}
        if(e.Button!=MouseButtons.Left)return;
        if(mode=="框选"){boxStart=e.Location;boxing=true;canvas.Capture=true;return;}
        var w=snapButton.Checked?current.Renderer.Snap(e.X,e.Y):current.View.ScreenToWorld(e.X,e.Y);
        if(mode=="测距"||mode=="面积"){if(pending.Count==0||Distance(pending[^1],w)>1e-8)pending.Add(w);if(mode=="测距"&&pending.Count==2)FinishMeasure();canvas.Invalidate();return;}
        if(mode=="批注"){string text=Prompt("文字批注","请输入批注内容");if(!string.IsNullOrWhiteSpace(text)){current.Marks.Add(new(){Space=ReviewStore.Space(current.Doc),Mode="批注",Points=new(){new[]{w.X,w.Y}},Text=text});current.Redo.Clear();canvas.Invalidate();}return;}
        ShowProperties(current.Renderer.HitTest(e.X,e.Y));
    }
    private void ChangeSelectedLayer(bool isolate)
    {
        if(current==null||selectedHit==null){Write("请先点选一个图元。");return;}
        ChangeLayer(selectedHit.LayerName,isolate);
    }
    private void ChangeLayer(string name,bool isolate)
    {
        if(current==null)return;
        if(!current.Doc.Layers.TryGetValue(name,out var layer)){Write("找不到图层："+name);return;}
        current.LayerHistory.Push(new(current.Doc.Layers.ToDictionary(kv=>kv.Key,kv=>(kv.Value.IsOff,kv.Value.IsFrozen)),current.Renderer.IsolatedLayer));
        if(isolate)
        {
            layer.IsOff=layer.IsFrozen=false;
            foreach(var primitive in current.Renderer.Scene.Where(p=>string.Equals(p.Layer,name,StringComparison.OrdinalIgnoreCase)))
                foreach(var parent in primitive.ParentLayers)if(current.Doc.Layers.TryGetValue(parent,out var ancestor))ancestor.IsOff=ancestor.IsFrozen=false;
            current.Renderer.IsolatedLayer=name;
        }
        else layer.IsOff=true;
        RefreshLayers();canvas.Invalidate();Write((isolate?"隔离显示图层：":"已关闭图层：")+name+" · 可用“恢复显隐”还原");
    }
    private void RestoreLayerState()
    {
        if(current==null)return;
        if(current.LayerHistory.Count==0){current.Renderer.IsolatedLayer=null;canvas.Invalidate();return;}
        var snapshot=current.LayerHistory.Pop();foreach(var (name,state) in snapshot.States)if(current.Doc.Layers.TryGetValue(name,out var layer)){layer.IsOff=state.Off;layer.IsFrozen=state.Frozen;}
        current.Renderer.IsolatedLayer=snapshot.IsolatedLayer;RefreshLayers();canvas.Invalidate();Write("已恢复上一次图层显隐，保留原有关闭/冻结状态。");
    }
    private void MouseMoveCanvas(object sender,MouseEventArgs e)
    {
        if(current==null)return;if(panning){current.View.Pan(e.X-last.X,e.Y-last.Y);last=e.Location;canvas.Invalidate();}
        if(boxing){box=Rectangle.FromLTRB(Math.Min(boxStart.X,e.X),Math.Min(boxStart.Y,e.Y),Math.Max(boxStart.X,e.X),Math.Max(boxStart.Y,e.Y));canvas.Invalidate();}
        cursor=snapButton.Checked&&mode!="选择"?current.Renderer.Snap(e.X,e.Y):current.View.ScreenToWorld(e.X,e.Y);coords.Text=$"X {cursor.X:0.###}   Y {cursor.Y:0.###}  {current.Doc.Units}";if(pending.Count>0)canvas.Invalidate();
    }
    private void MouseUpCanvas(object sender,MouseEventArgs e)
    {
        if(e.Button==MouseButtons.Middle||e.Button==MouseButtons.Left){panning=false;canvas.Capture=false;}
        if(boxing){boxing=false;if(box.Width>5&&box.Height>5){var a=current.View.ScreenToWorld(box.Left,box.Bottom);var b=current.View.ScreenToWorld(box.Right,box.Top);FitBounds(a.X,a.Y,b.X,b.Y);}box=Rectangle.Empty;canvas.Invalidate();}
    }
    private static double Distance(Pt2 a,Pt2 b)=>Math.Sqrt(Math.Pow(a.X-b.X,2)+Math.Pow(a.Y-b.Y,2));
    private void FinishMeasure()
    {
        if(current==null||pending.Count<(mode=="面积"?3:2))return;if(!current.Doc.HasKnownUnits){Write("测量单位与比例尚未设置，未生成测量结果。");return;}double value=0;
        if(mode=="面积"){value=PolygonTools.Area(pending);}else value=Distance(pending[0],pending[1]);
        value *= Math.Pow(current.Doc.MeasurementScale,mode=="面积"?2:1); string text=$"{(current.Doc.Issues.Any(i=>i.Severity=="缺失")?"参考·":"")}{mode} {value:N3} {current.Doc.Units}"+(mode=="面积"?"²":"");current.Marks.Add(new(){Space=ReviewStore.Space(current.Doc),Mode=mode,Text=text,Points=pending.Select(p=>new[]{p.X,p.Y}).ToList()});current.Redo.Clear();pending.Clear();Write(text);canvas.Invalidate();
    }
    private void Undo(){if(current?.Marks.Count>0){current.Redo.Push(current.Marks[^1]);current.Marks.RemoveAt(current.Marks.Count-1);canvas.Invalidate();}}
    private void Redo(){if(current?.Redo.Count>0){current.Marks.Add(current.Redo.Pop());canvas.Invalidate();}}
    private void PaintCanvas(object sender,SKPaintSurfaceEventArgs e)
    {
        if(current==null){e.Surface.Canvas.Clear(new SKColor(25,30,38));using var paint=new SKPaint{Color=new SKColor(126,153,181),TextSize=24,IsAntialias=true,Typeface=SKTypeface.FromFamilyName("Microsoft YaHei")};e.Surface.Canvas.DrawText("TzCAD Studio",70,90,paint);paint.TextSize=15;e.Surface.Canvas.DrawText("打开或拖入图纸，开始查看、测量和校核",70,127,paint);return;}
        current.View.ControlSize=canvas.Size;current.Renderer.Draw(e.Surface.Canvas);DrawMarks(e.Surface.Canvas);stats.Text=$"{current.Renderer.LastDrawnCount:N0} / {current.Renderer.Scene.Count:N0} 绘制几何 · {mode}";
        if(selectedHit!=null)
        {
            var at=current.View.WorldToScreen(selectedHit.WorldX,selectedHit.WorldY);
            using var marker=new SKPaint{Color=new SKColor(255,206,67),Style=SKPaintStyle.Stroke,StrokeWidth=2,IsAntialias=true};
            e.Surface.Canvas.DrawCircle(at,8,marker);e.Surface.Canvas.DrawLine(at.X-13,at.Y,at.X+13,at.Y,marker);e.Surface.Canvas.DrawLine(at.X,at.Y-13,at.X,at.Y+13,marker);
        }
        if(boxing){using var p=new SKPaint{Style=SKPaintStyle.Stroke,Color=SKColors.DeepSkyBlue,StrokeWidth=1};e.Surface.Canvas.DrawRect(new SKRect(box.Left,box.Top,box.Right,box.Bottom),p);}
    }
    private void DrawMarks(SKCanvas c)
    {
        using var line=new SKPaint{Color=new SKColor(255,193,74),StrokeWidth=2,Style=SKPaintStyle.Stroke,IsAntialias=true};using var text=new SKPaint{Color=new SKColor(255,210,110),TextSize=16,IsAntialias=true,Typeface=SKTypeface.FromFamilyName("Microsoft YaHei")};
        void Draw(IEnumerable<Pt2> points,string label,bool closed){var pts=points.ToArray();if(pts.Length==0)return;using var path=new SKPath();var first=current.View.WorldToScreen(pts[0].X,pts[0].Y);path.MoveTo(first);foreach(var pt in pts.Skip(1))path.LineTo(current.View.WorldToScreen(pt.X,pt.Y));if(closed)path.Close();c.DrawPath(path,line);c.DrawText(label??"",first.X+8,first.Y-8,text);}
        foreach(var mark in current.Marks.Where(m=>m.Space==ReviewStore.Space(current.Doc)))Draw(mark.Points.Select(p=>new Pt2(p[0],p[1])),mark.Text,mark.Mode=="面积"||mark.Mode=="轮廓");if(pending.Count>0)Draw(pending.Append(cursor),"",false);
    }
    private void Search()
    {
        if(current==null||string.IsNullOrWhiteSpace(find.Text))return;string query=find.Text.Trim();var hits=current.Renderer.Scene.Where(p=>p.Text?.Contains(query,StringComparison.OrdinalIgnoreCase)==true||p.TopEntity.Handle.Equals(query,StringComparison.OrdinalIgnoreCase)).ToArray();
        if(hits.Length==0){Write("未找到可显示的文字/句柄；空代理对象请查看兼容性面板。");return;}var p=hits[searchIndex++%hits.Length];FitBounds(p.MinX,p.MinY,p.MaxX,p.MaxY);ShowProperties(new(){Entity=p.Entity,TopEntity=p.TopEntity,Layer=p.Layer,WorldX=p.Points[0].X,WorldY=p.Points[0].Y});Write($"找到 {hits.Length} 项 · {p.TopEntity.Handle}");
    }
    private void OffsetShape(){if(current!=null&&!current.Doc.HasKnownUnits){SetMeasurementUnits();if(!current.Doc.HasKnownUnits)return;}if(current==null||selectedShape==null){Write("请先点选一个闭合多段线或圆，再使用轮廓偏移。");return;}string input=Prompt("轮廓偏移","输入距离（正值向外、负值向内，单位："+current.Doc.Units+"）");if(!double.TryParse(input,out double distance)||!double.IsFinite(distance))return;foreach(var path in PolygonTools.Offset(selectedShape.Points,distance/current.Doc.MeasurementScale))current.Marks.Add(new(){Space=ReviewStore.Space(current.Doc),Mode="轮廓",Text="偏移 "+distance,Points=path.Select(p=>new[]{p.X,p.Y}).ToList()});current.Redo.Clear();canvas.Invalidate();Write("已生成独立偏移轮廓，可撤销或导出。");}
    private void Execute(string text)
    {
        Write("> "+text);string key=text.Trim().ToUpperInvariant();if(key is "DIST" or "D")SetMode("测距");else if(key is "AREA" or "A")SetMode("面积");else if(key is "TEXT" or "T")SetMode("批注");else if(key is "ZOOM E" or "Z E" or "FIT")Fit();else if(key=="OPEN")Open();else if(key=="PNG")Export("png");else if(key=="PDF")Export("pdf");else if(key=="LAYON")SetLayers(true);else if(key=="LAYOFF")ChangeSelectedLayer(false);else if(key=="LAYISO")ChangeSelectedLayer(true);else if(key=="LAYUNISO")RestoreLayerState();else if(key=="UNDO")Undo();else if(key=="REDO")Redo();else if(key.StartsWith("FIND ")){find.Text=text.Trim()[5..];Search();}else Write("未知命令。支持 OPEN、ZOOM E、DIST、AREA、TEXT、FIND、LAYON、LAYOFF、UNDO、REDO、PNG、PDF。");
    }
    private void RenderOutput(SKCanvas c,int width,int height)
    {
        var v=current.View;var saved=(v.Scale,v.OffsetX,v.OffsetY,v.ControlSize);
        try
        {
            int footer=38;v.ControlSize=new(width,height-footer);v.FitTo(current.Doc);
            c.Save();c.ClipRect(new SKRect(0,0,width,height-footer));current.Renderer.Draw(c);DrawMarks(c);c.Restore();
            using var background=new SKPaint{Color=new SKColor(245,236,218)};c.DrawRect(0,height-footer,width,footer,background);
            using var label=new SKPaint{Color=new SKColor(115,48,30),TextSize=15,IsAntialias=true,Typeface=SKTypeface.FromFamilyName("Microsoft YaHei")};
            string fingerprint=current.Doc.SourceSha256.Length>=12?current.Doc.SourceSha256[..12]:"未知";
            string note=$"参考输出 · 待原图核对 · 缺失 {current.Doc.Issues.Count(i=>i.Severity=="缺失")} / 精度提示 {current.Doc.Issues.Count(i=>i.Severity=="精度")} · 源图 {fingerprint}";
            c.DrawText(note,12,height-13,label);
        }
        finally{v.Scale=saved.Scale;v.OffsetX=saved.OffsetX;v.OffsetY=saved.OffsetY;v.ControlSize=saved.ControlSize;}
    }
    private void SetMeasurementUnits()
    {
        if(current==null)return;
        using var dialog=new Form{Text="测量单位与比例",Width=480,Height=240,StartPosition=FormStartPosition.CenterParent};
        var description=new Label{Left=16,Top=16,Width=440,Height=46,Text="设置 1 个图纸坐标单位代表的实际长度。\n请按已知尺寸核对；不会改变原图坐标。"};
        var scale=new TextBox{Left=16,Top=78,Width=200,Text=current.Doc.MeasurementScale.ToString(System.Globalization.CultureInfo.CurrentCulture)};
        var unit=new ComboBox{Left=230,Top=78,Width=200,DropDownStyle=ComboBoxStyle.DropDownList};unit.Items.AddRange(new[]{"毫米","厘米","米","英寸"});unit.SelectedItem=current.Doc.HasKnownUnits?current.Doc.Units:"毫米";if(unit.SelectedIndex<0)unit.SelectedIndex=0;
        var ok=new Button{Text="应用",Left=230,Top=135,Width=95};var cancel=new Button{Text="取消",Left=335,Top=135,Width=95,DialogResult=DialogResult.Cancel};
        ok.Click+=(_,_)=>{if(!double.TryParse(scale.Text,out var value)||!double.IsFinite(value)||value<=0||value>1e12){description.Text="请输入大于 0 且有限的比例数值。";return;}current.Doc.MeasurementScale=value;current.Doc.Units=unit.Text;dialog.DialogResult=DialogResult.OK;};
        dialog.Controls.AddRange(new Control[]{description,scale,unit,ok,cancel});dialog.AcceptButton=ok;dialog.CancelButton=cancel;
        if(dialog.ShowDialog(this)==DialogResult.OK){RefreshIssues();ShowProperties(null);Write($"测量比例：1 图纸坐标单位 = {current.Doc.MeasurementScale} {current.Doc.Units}；请核对已知尺寸。");}
    }
    private void Export(string format)
    {
        if(current==null)return;using var dlg=new SaveFileDialog{Filter=$"{format.ToUpperInvariant()} 文件|*.{format}",FileName=Path.GetFileNameWithoutExtension(current.File)+"."+format};if(dlg.ShowDialog(this)!=DialogResult.OK)return;
        try{if(format=="pdf"){using var pdf=SKDocument.CreatePdf(dlg.FileName);var c=pdf.BeginPage(1600,1000);RenderOutput(c,1600,1000);pdf.EndPage();pdf.Close();}else{using var surface=SKSurface.Create(new SKImageInfo(2400,1600));RenderOutput(surface.Canvas,2400,1600);using var image=surface.Snapshot();using var data=image.Encode(SKEncodedImageFormat.Png,100);using var file=File.Create(dlg.FileName);data.SaveTo(file);}File.WriteAllText(dlg.FileName+".compatibility.json",JsonSerializer.Serialize(new{Source=current.File,current.Doc.SourceSha256,current.Doc.Units,current.Doc.MeasurementScale,Space=ReviewStore.Space(current.Doc),Issues=current.Doc.Issues},new JsonSerializerOptions{WriteIndented=true}));Write("已导出参考图与配套兼容性报告："+dlg.FileName);}catch(Exception ex){Write("导出失败："+ex.Message);}
    }
    private void Print()
    {
        if(current==null)return;using var doc=new PrintDocument();doc.DefaultPageSettings.Landscape=true;doc.PrintPage+=(_,e)=>{using var surface=SKSurface.Create(new SKImageInfo(2400,1600));RenderOutput(surface.Canvas,2400,1600);using var image=surface.Snapshot();using var data=image.Encode(SKEncodedImageFormat.Png,100);using var stream=new MemoryStream(data.ToArray());using var bitmap=System.Drawing.Image.FromStream(stream);var b=e.MarginBounds;double ratio=Math.Min(b.Width/2400.0,b.Height/1600.0);e.Graphics.DrawImage(bitmap,new Rectangle(b.X,b.Y,(int)(2400*ratio),(int)(1600*ratio)));};using var preview=new PrintPreviewDialog{Document=doc,Width=1100,Height=800};preview.ShowDialog(this);
    }
    private void SaveReview(){if(current==null)return;using var d=new SaveFileDialog{Filter="TzCAD 批注|*.tzreview.json",FileName=Path.GetFileNameWithoutExtension(current.File)+".tzreview.json"};if(d.ShowDialog(this)==DialogResult.OK){File.WriteAllText(d.FileName,ReviewStore.Save(current.Doc,current.Marks));Write("已保存独立批注，原 DWG 未改动。");}}
    private void LoadReview(){if(current==null)return;using var d=new OpenFileDialog{Filter="TzCAD 批注|*.tzreview.json"};if(d.ShowDialog(this)!=DialogResult.OK)return;try{var marks=ReviewStore.Load(current.Doc,File.ReadAllText(d.FileName));current.Marks.AddRange(marks);current.Redo.Clear();canvas.Invalidate();}catch(Exception ex){Write("加载批注失败："+ex.Message);}}
    private void SaveIssues(){if(current==null)return;using var d=new SaveFileDialog{Filter="JSON 报告|*.json",FileName=Path.GetFileNameWithoutExtension(current.File)+"-兼容性.json"};if(d.ShowDialog(this)==DialogResult.OK)File.WriteAllText(d.FileName,JsonSerializer.Serialize(new{Source=current.File,Version=current.Doc.DwgVersion,Units=current.Doc.Units,RecoveredTables=current.Doc.RecoveredTables,Issues=current.Doc.Issues},new JsonSerializerOptions{WriteIndented=true}));}
    private string Prompt(string title,string description){using var form=new Form{Text=title,Width=450,Height=160,StartPosition=FormStartPosition.CenterParent};var input=new TextBox{Left=16,Top=38,Width=400};var label=new Label{Text=description,Left=16,Top=12,Width=400};var ok=new Button{Text="确定",DialogResult=DialogResult.OK,Left=325,Top=74};form.Controls.AddRange(new Control[]{input,label,ok});form.AcceptButton=ok;return form.ShowDialog(this)==DialogResult.OK?input.Text:null;}

    internal async Task RunSmokeAsync(string file, string output)
    {
        Directory.CreateDirectory(output);
        var checks = new List<string>();
        try
        {
            await LoadFile(file);
            if (current == null) throw new Exception("图纸未成功载入窗口");
            checks.Add("async-open"); current.Doc.Units="毫米"; current.Doc.MeasurementScale=1;
            if (tabs.TabPages.Count != 1 || layers.Rows.Count != current.Doc.Layers.Count) throw new Exception("图纸标签/图层表未同步");
            checks.Add("tabs-and-layer-palette");
            string layerName = current.Doc.Layers.Keys.First(); layerFilter.Text = layerName;
            if (layers.Rows.Cast<DataGridViewRow>().Any(r => r.Visible && !((LayerInfo)r.Tag).Name.Contains(layerName,StringComparison.OrdinalIgnoreCase))) throw new Exception("图层筛选失败");
            layerFilter.Clear(); checks.Add("layer-filter");
            IEnumerable<Control> Descendants(Control control) => control.Controls.Cast<Control>().SelectMany(c => new[] { c }.Concat(Descendants(c)));
            Descendants(this).OfType<Button>().Single(b => b.Text == "全关").PerformClick();
            using (var s = SKSurface.Create(new SKImageInfo(800,600))) { current.Renderer.Draw(s.Canvas); if(current.Renderer.LastDrawnCount!=0)throw new Exception("全关图层仍绘制"); }
            Descendants(this).OfType<Button>().Single(b => b.Text == "全开").PerformClick(); checks.Add("layer-visibility-button-events");
            var picked=current.Renderer.Scene.First(p=>current.Doc.Layers.ContainsKey(p.Layer)&&p.Layer!="0");
            ShowProperties(new(){Entity=picked.Entity,TopEntity=picked.TopEntity,Layer=picked.Layer,WorldX=picked.Points[0].X,WorldY=picked.Points[0].Y});
            bool beforeOff=current.Doc.Layers[picked.Layer].IsOff;
            hideElementLayer.PerformClick();if(!current.Doc.Layers[picked.Layer].IsOff)throw new Exception("选图元关闭所属层失败");
            RestoreLayerState();if(current.Doc.Layers[picked.Layer].IsOff!=beforeOff)throw new Exception("恢复选中图层显隐失败");
            isolateElementLayer.PerformClick();if(current.Renderer.IsolatedLayer!=picked.Layer)throw new Exception("选中图元隔离图层失败");
            RestoreLayerState();if(current.Renderer.IsolatedLayer!=null)throw new Exception("退出隔离失败");checks.Add("picked-entity-hide-isolate-restore-layer");
            var text = current.Renderer.Scene.FirstOrDefault(p=>p.Text?.Contains("负荷计算表")==true);
            if(text!=null){find.Text="负荷计算表";Search();checks.Add("find-recovered-table");}
            SetMode("测距");pending.Add(new(0,0));pending.Add(new(3000,4000));FinishMeasure();
            if(current.Marks.Count!=1||!current.Marks[0].Text.Contains("5,000"))throw new Exception("测距失败");
            Undo();if(current.Marks.Count!=0)throw new Exception("撤销失败");Redo();if(current.Marks.Count!=1)throw new Exception("重做失败");checks.Add("measure-undo-redo");
            SetMode("面积");pending.AddRange(new[]{new Pt2(0,0),new Pt2(10,0),new Pt2(10,10),new Pt2(0,10)});FinishMeasure();if(current.Marks.Count!=2)throw new Exception("面积工具失败");checks.Add("area-tool");
            current.Doc.Units="图纸单位";mode="测距";pending.AddRange(new[]{new Pt2(0,0),new Pt2(3,4)});FinishMeasure();
            if(current.Marks.Count!=2)throw new Exception("单位未知时仍生成测量结果");pending.Clear();checks.Add("unknown-unit-guard");
            current.Doc.Units="毫米";current.Doc.MeasurementScale=2;SetMode("测距");pending.AddRange(new[]{new Pt2(0,0),new Pt2(3000,4000)});FinishMeasure();
            if(!current.Marks[^1].Text.Contains("10,000"))throw new Exception("测量比例换算失败");checks.Add("measurement-scale");
            using(var pdf=SKDocument.CreatePdf(Path.Combine(output,"ui-smoke.pdf"))){var c=pdf.BeginPage(1200,800);RenderOutput(c,1200,800);pdf.EndPage();pdf.Close();}
            using(var surface=SKSurface.Create(new SKImageInfo(1200,800))){RenderOutput(surface.Canvas,1200,800);using var image=surface.Snapshot();using var data=image.Encode(SKEncodedImageFormat.Png,100);using var dest=File.Create(Path.Combine(output,"ui-smoke.png"));data.SaveTo(dest);}checks.Add("png-pdf-export");
            File.WriteAllText(Path.Combine(output,"ui-smoke.json"),JsonSerializer.Serialize(new{passed=true,checks,note="In-process WinForms logic smoke test; not a substitute for physical mouse/keyboard or Tianzheng pixel validation."},new JsonSerializerOptions{WriteIndented=true}));
        }
        catch(Exception ex){Environment.ExitCode=1;File.WriteAllText(Path.Combine(output,"ui-smoke.json"),JsonSerializer.Serialize(new{passed=false,checks,error=ex.ToString()},new JsonSerializerOptions{WriteIndented=true}));}
        finally {Close();}
    }
}





