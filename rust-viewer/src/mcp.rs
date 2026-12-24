use crate::{dwg, model::Drawing};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::{Component, Path, PathBuf},
};

const VERSION: &str = "2025-11-25";
const MAX_FRAME: usize = 1024 * 1024;

const TOOLS: [(&str, &str); 3] = [
    (
        "inspect_drawing",
        "Read drawing units, spaces, entity totals, and compatibility counts.",
    ),
    (
        "list_layers",
        "List original layer names, colors, and default visibility.",
    ),
    (
        "list_issues",
        "List compatibility issues for a drawing space. The default space index is 0.",
    ),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    path: String,
    #[serde(default)]
    space: Option<usize>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: Option<usize>,
}

struct Server {
    root: PathBuf,
    initialized: bool,
}

impl Server {
    fn drawing_path(&self, input: &str) -> Result<PathBuf> {
        let relative = Path::new(input);
        ensure!(
            !input.is_empty()
                && !input.contains([':', '\0'])
                && relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "Use a relative path inside the configured drawings directory"
        );
        let ext = relative
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        ensure!(
            ext.eq_ignore_ascii_case("dwg") || ext.eq_ignore_ascii_case("dxf"),
            "Only DWG and DXF drawings are supported"
        );
        let path = self
            .root
            .join(relative)
            .canonicalize()
            .context("Drawing not found")?;
        ensure!(
            path.starts_with(&self.root) && path.is_file(),
            "Drawing must be a file inside the configured directory"
        );
        Ok(path)
    }

    fn call(&self, params: &Value) -> Result<Value> {
        let name = params["name"].as_str().context("Tool name is required")?;
        ensure!(TOOLS.iter().any(|(tool, _)| *tool == name), "Unknown tool");
        let args: Arguments = serde_json::from_value(params["arguments"].clone())
            .context("Invalid tool arguments")?;
        let limit = args.limit.unwrap_or(50);
        ensure!(
            (1..=200).contains(&limit),
            "limit must be between 1 and 200"
        );
        ensure!(
            name == "list_issues" || args.space.is_none(),
            "space only applies to list_issues"
        );
        ensure!(
            name != "inspect_drawing" || (args.offset == 0 && args.limit.is_none()),
            "Pagination only applies to list tools"
        );
        let drawing = dwg::open(&self.drawing_path(&args.path)?, None)?;
        match name {
            "inspect_drawing" => Ok(summary(&drawing)),
            "list_layers" => {
                let total = drawing.layers.len();
                let items: Vec<_> = drawing
                    .layers
                    .iter()
                    .skip(args.offset)
                    .take(limit)
                    .map(|l| json!({"name":l.name, "color":l.color, "visible":l.visible}))
                    .collect();
                Ok(page(total, args.offset, items))
            }
            "list_issues" => {
                let space = drawing
                    .spaces
                    .get(args.space.unwrap_or(0))
                    .context("Unknown drawing space")?;
                let items: Vec<_> = space.issues.iter().skip(args.offset).take(limit).collect();
                let mut result = page(space.issues.len(), args.offset, items);
                result["space"] = json!(space.name);
                Ok(result)
            }
            _ => unreachable!(),
        }
    }

    fn dispatch(&mut self, request: Value) -> Option<Value> {
        let id = request.get("id");
        let valid_id = id.is_none_or(|value| value.is_string() || value.is_i64() || value.is_u64());
        let method = request.get("method").and_then(Value::as_str);
        if request["jsonrpc"] != "2.0" || method.is_none() || !valid_id {
            return Some(error(
                if valid_id {
                    id.cloned().unwrap_or(Value::Null)
                } else {
                    Value::Null
                },
                -32600,
                "Invalid Request",
            ));
        }
        let method = method.unwrap();
        let id = id?.clone();
        let params = &request["params"];
        let result = match method {
            "initialize" => {
                let Some(requested) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "protocolVersion is required"));
                };
                let agreed = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | VERSION => requested,
                    _ => VERSION,
                };
                self.initialized = true;
                json!({
                    "protocolVersion": agreed,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name":"tzcad-studio","version":env!("CARGO_PKG_VERSION")}
                })
            }
            "ping" => json!({}),
            _ if !self.initialized => return Some(error(id, -32002, "Server not initialized")),
            "tools/list" => json!({"tools": TOOLS.iter().map(|(name, description)| {
                let mut properties = json!({"path":{"type":"string","description":"File path relative to the configured drawings directory"}});
                if *name != "inspect_drawing" {
                    properties["offset"] = json!({"type":"integer","minimum":0});
                    properties["limit"] = json!({"type":"integer","minimum":1,"maximum":200});
                }
                if *name == "list_issues" {
                    properties["space"] = json!({"type":"integer","minimum":0});
                }
                json!({"name":name,"description":description,"annotations":{"readOnlyHint":true,"openWorldHint":false},
                    "inputSchema":{"type":"object","properties":properties,"required":["path"],"additionalProperties":false}})
            }).collect::<Vec<_>>()}),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                if !TOOLS.iter().any(|(tool, _)| *tool == name) {
                    return Some(error(id, -32602, "Unknown tool"));
                }
                match self.call(params) {
                    Ok(value) => {
                        json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value})
                    }
                    Err(problem) => {
                        json!({"content":[{"type":"text","text":problem.to_string()}],"isError":true})
                    }
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn page(total: usize, offset: usize, items: Vec<impl serde::Serialize>) -> Value {
    let next = offset.saturating_add(items.len());
    json!({"total":total,"offset":offset,"items":items,"next_offset":(next < total).then_some(next)})
}

pub fn summary(drawing: &Drawing) -> Value {
    let spaces: Vec<_> = drawing.spaces.iter().map(|s| json!({
        "name":s.name,"roots":s.roots,"retained_handles":s.handles,"drawables":s.items.len(),
        "missing":s.missing,"missing_by_type":crate::model::missing_by_type(&s.issues),
        "precision_notes":s.issues.iter().filter(|i|!i.missing).count(),
        "acis_outlines":s.issues.iter().filter(|i|i.message.starts_with("从 DWG 的标准 ACIS")).count(),
        "dimension_shapes":s.issues.iter().filter(|i|i.message.starts_with("按标准标注")).count(),
        "native_recovered":s.issues.iter().filter(|i|i.message.starts_with("由本机天正")).count(),
    })).collect();
    json!({"spaces":spaces,"layers":drawing.layers.len(),"units":drawing.units,
        "attached_references":drawing.external_refs.len(),"warnings":drawing.warnings})
}

pub fn run(root: &Path) -> Result<()> {
    let root = root.canonicalize().context("无法打开 MCP 图纸目录")?;
    ensure!(root.is_dir(), "MCP 路径必须是目录");
    let mut server = Server {
        root,
        initialized: false,
    };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if (&mut input)
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut buffer)?
            == 0
        {
            return Ok(());
        }
        if buffer.len() > MAX_FRAME {
            bail!("MCP message exceeds 1 MiB");
        }
        let response = match serde_json::from_slice(&buffer) {
            Ok(request) => server.dispatch(request),
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(value) = response {
            serde_json::to_writer(&mut output, &value)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reads_files_inside_root_and_lists_read_only_tools() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("sample.DWG"), []).unwrap();
        let mut server = Server {
            root: folder.path().canonicalize().unwrap(),
            initialized: false,
        };
        assert!(server.drawing_path("sample.DWG").is_ok());
        assert!(server.drawing_path("../sample.DWG").is_err());
        assert!(server.drawing_path("sample.DWG:copy.dwg").is_err());
        let response = server
            .dispatch(json!({"jsonrpc":"2.0","id":1,"method":"initialize",
            "params":{"protocolVersion":VERSION}}))
            .unwrap();
        assert_eq!(response["result"]["protocolVersion"], VERSION);
        assert!(
            server
                .dispatch(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .is_none()
        );
        let tools = server
            .dispatch(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 3);
        let blocked = server
            .dispatch(json!({"jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"inspect_drawing","arguments":{"path":"../outside.dwg"}}}))
            .unwrap();
        assert_eq!(blocked["result"]["isError"], true);
    }
}
