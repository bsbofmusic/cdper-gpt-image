use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{self, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, Message, WebSocket};
use url::Url;

#[derive(Debug)]
struct Cli {
    cdp: String,
    command: Command,
}

#[derive(Debug)]
enum Command {
    Generate {
        prompt: Option<String>,
        prompt_file: Option<PathBuf>,
        prompt_args: Vec<String>,
        images: Vec<PathBuf>,
        out: Option<PathBuf>,
        timeout_sec: u64,
    },
    Edit {
        url: String,
        prompt: Option<String>,
        prompt_file: Option<PathBuf>,
        prompt_args: Vec<String>,
        out: Option<PathBuf>,
        timeout_sec: u64,
    },
    Extract {
        url: Option<String>,
        out: Option<PathBuf>,
        timeout_sec: u64,
    },
}

fn parse_args() -> Result<Cli> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        process::exit(0);
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cdper-gpt-image {}", env!("CARGO_PKG_VERSION"));
        process::exit(0);
    }
    let mut cdp = "http://127.0.0.1:9222".to_string();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--cdp" {
            if i + 1 >= args.len() {
                return Err(anyhow!("--cdp requires value"));
            }
            cdp = args.remove(i + 1);
            args.remove(i);
        } else {
            i += 1;
        }
    }
    let cmd = args
        .first()
        .cloned()
        .ok_or_else(|| anyhow!("missing command"))?;
    let rest = &args[1..];
    let command = match cmd.as_str() {
        "generate" => parse_generate(rest)?,
        "edit" => parse_edit(rest)?,
        "extract" => parse_extract(rest)?,
        other => return Err(anyhow!("unknown command: {}", other)),
    };
    Ok(Cli { cdp, command })
}

fn parse_generate(args: &[String]) -> Result<Command> {
    let mut prompt = None;
    let mut prompt_file = None;
    let mut images = Vec::new();
    let mut out = None;
    let mut timeout_sec = 420u64;
    let mut prompt_args = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prompt" => {
                prompt = Some(next(args, i)?);
                i += 2;
            }
            "--prompt-file" => {
                prompt_file = Some(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--image" => {
                images.push(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--out" | "-o" => {
                out = Some(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--timeout-sec" => {
                timeout_sec = next(args, i)?.parse()?;
                i += 2;
            }
            x if x.starts_with('-') => return Err(anyhow!("unknown option for generate: {}", x)),
            x => {
                prompt_args.push(x.to_string());
                i += 1;
            }
        }
    }
    Ok(Command::Generate {
        prompt,
        prompt_file,
        prompt_args,
        images,
        out,
        timeout_sec,
    })
}

fn parse_edit(args: &[String]) -> Result<Command> {
    let mut url = None;
    let mut prompt = None;
    let mut prompt_file = None;
    let mut out = None;
    let mut timeout_sec = 420u64;
    let mut prompt_args = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" => {
                url = Some(next(args, i)?);
                i += 2;
            }
            "--prompt" => {
                prompt = Some(next(args, i)?);
                i += 2;
            }
            "--prompt-file" => {
                prompt_file = Some(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--out" | "-o" => {
                out = Some(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--timeout-sec" => {
                timeout_sec = next(args, i)?.parse()?;
                i += 2;
            }
            x if x.starts_with('-') => return Err(anyhow!("unknown option for edit: {}", x)),
            x => {
                prompt_args.push(x.to_string());
                i += 1;
            }
        }
    }
    Ok(Command::Edit {
        url: url.ok_or_else(|| anyhow!("edit requires --url"))?,
        prompt,
        prompt_file,
        prompt_args,
        out,
        timeout_sec,
    })
}

fn parse_extract(args: &[String]) -> Result<Command> {
    let mut url = None;
    let mut out = None;
    let mut timeout_sec = 90u64;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" => {
                url = Some(next(args, i)?);
                i += 2;
            }
            "--current" => {
                i += 1;
            }
            "--out" | "-o" => {
                out = Some(PathBuf::from(next(args, i)?));
                i += 2;
            }
            "--timeout-sec" => {
                timeout_sec = next(args, i)?.parse()?;
                i += 2;
            }
            x => return Err(anyhow!("unknown option for extract: {}", x)),
        }
    }
    Ok(Command::Extract {
        url,
        out,
        timeout_sec,
    })
}

fn next(args: &[String], i: usize) -> Result<String> {
    args.get(i + 1)
        .cloned()
        .ok_or_else(|| anyhow!("{} requires value", args[i]))
}
fn print_help() {
    eprintln!(
        "Usage:
  cdper-gpt-image generate [--image PATH] [--prompt TEXT|PROMPT...] [--out PATH]
  cdper-gpt-image edit --url CHATGPT_URL [--prompt TEXT|PROMPT...] [--out PATH]
  cdper-gpt-image extract [--url CHATGPT_URL|--current] [--out PATH]
Options: --cdp http://127.0.0.1:9222 --timeout-sec N --prompt-file PATH"
    );
}

#[derive(Debug, Clone)]
struct Tab {
    url: String,
    ws: String,
}

#[derive(Serialize)]
struct JsonOut {
    ok: bool,
    command: String,
    out: Option<String>,
    width: Option<u64>,
    height: Option<u64>,
    content_type: Option<String>,
    conversation_url: Option<String>,
    elapsed_ms: u128,
    error: Option<String>,
}

struct CdpPage {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl CdpPage {
    fn connect(ws_url: &str) -> Result<Self> {
        let url = Url::parse(ws_url).context("invalid websocket url")?;
        let (ws, _) = connect(url).context("connect page websocket")?;
        let mut page = Self { ws, next_id: 1 };
        let _ = page.cmd("Runtime.enable", json!({}));
        let _ = page.cmd("Page.enable", json!({}));
        Ok(page)
    }
    fn cmd(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.ws.send(Message::Text(
            json!({"id": id, "method": method, "params": params}).to_string(),
        ))?;
        loop {
            let msg = self.ws.read()?;
            let text = match msg {
                Message::Text(t) => t,
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Ping(p) => {
                    let _ = self.ws.send(Message::Pong(p));
                    continue;
                }
                Message::Pong(_) => continue,
                Message::Close(_) => return Err(anyhow!("CDP websocket closed")),
                _ => continue,
            };
            let v: Value = serde_json::from_str(&text)?;
            if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(anyhow!("CDP {method} error: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }
    fn bring_to_front(&mut self) -> Result<()> {
        self.cmd("Page.bringToFront", json!({}))?;
        Ok(())
    }
    fn runtime_evaluate_json_string(&mut self, expression: String) -> Result<Value> {
        let mut last_context_err = String::new();
        for _ in 0..20 {
            match self.cmd(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
            ) {
                Ok(result) => return Ok(result),
                Err(e) => {
                    let msg = format!("{:#}", e);
                    if msg.contains("Cannot find default execution context")
                        || msg.contains("Execution context was destroyed")
                    {
                        last_context_err = msg;
                        sleep(Duration::from_millis(500));
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Err(anyhow!(
            "Runtime.evaluate context not ready after retries: {}",
            last_context_err
        ))
    }
    fn eval_json(&mut self, body: &str) -> Result<Value> {
        let expr = format!("JSON.stringify((() => {{ {} }})())", body);
        let result = self.runtime_evaluate_json_string(expr)?;
        if let Some(exc) = result.get("exceptionDetails") {
            return Err(anyhow!("Runtime exception: {exc}"));
        }
        let value = result
            .get("result")
            .and_then(|r| r.get("value"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Runtime.evaluate did not return string: {result}"))?;
        Ok(serde_json::from_str(value)?)
    }
    fn eval_json_async(&mut self, js_body: &str) -> Result<Value> {
        let expr = format!("(async () => {{ {} }})()", js_body);
        let result = self.runtime_evaluate_json_string(expr)?;
        if let Some(exc) = result.get("exceptionDetails") {
            return Err(anyhow!("Runtime exception: {exc}"));
        }
        let value = result
            .get("result")
            .and_then(|r| r.get("value"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Runtime.evaluate async did not return string: {result}"))?;
        Ok(serde_json::from_str(value)?)
    }
    fn upload_files(&mut self, files: &[PathBuf]) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let doc = self.cmd("DOM.getDocument", json!({"depth": -1, "pierce": true}))?;
        let root = doc
            .get("root")
            .and_then(|r| r.get("nodeId"))
            .and_then(|n| n.as_u64())
            .ok_or_else(|| anyhow!("missing root.nodeId"))?;
        let q = self.cmd(
            "DOM.querySelector",
            json!({"nodeId": root, "selector": "input[type=\"file\"]"}),
        )?;
        let node_id = q
            .get("nodeId")
            .and_then(|n| n.as_u64())
            .ok_or_else(|| anyhow!("missing nodeId"))?;
        if node_id == 0 {
            return Err(anyhow!("No input[type=file] found"));
        }
        let abs: Vec<String> = files
            .iter()
            .map(|p| absolutize(p).map(|x| x.to_string_lossy().to_string()))
            .collect::<Result<_>>()?;
        self.cmd(
            "DOM.setFileInputFiles",
            json!({"nodeId": node_id, "files": abs}),
        )?;
        Ok(())
    }
    fn insert_prompt(&mut self, prompt: &str) -> Result<()> {
        self.eval_json(r#"const el=document.querySelector('#prompt-textarea'); if(!el) return {ok:false,error:'no composer'}; el.scrollIntoView({block:'center'}); el.focus(); return {ok:true};"#)?;
        self.cmd("Input.insertText", json!({"text": prompt}))?;
        Ok(())
    }
    fn click_send(&mut self) -> Result<()> {
        let target = self.eval_json(r#"
            const buttons=[...document.querySelectorAll('button')].map(b=>{const r=b.getBoundingClientRect(); const label=[b.getAttribute('aria-label'),b.getAttribute('data-testid'),b.innerText].filter(Boolean).join(' '); return {label,x:r.x,y:r.y,w:r.width,h:r.height,disabled:!!b.disabled,visible:r.width>0&&r.height>0};}).filter(b=>b.visible&&!b.disabled);
            let t=buttons.find(b=>/send-button|发送|Send prompt|Send/i.test(b.label));
            if(!t) t=buttons.filter(b=>b.y>window.innerHeight*0.55).sort((a,b)=>b.x-a.x)[0];
            if(!t) return {ok:false}; return {ok:true,x:t.x+t.w/2,y:t.y+t.h/2,label:t.label};
        "#)?;
        if !target.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err(anyhow!("send button not found"));
        }
        let x = target.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let y = target.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
        self.cmd(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y,"button":"none"}),
        )?;
        self.cmd(
            "Input.dispatchMouseEvent",
            json!({"type":"mousePressed","x":x,"y":y,"button":"left","clickCount":1}),
        )?;
        self.cmd(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseReleased","x":x,"y":y,"button":"left","clickCount":1}),
        )?;
        sleep(Duration::from_secs(2));
        if self.composer_has_text()? {
            // React/ProseMirror sometimes ignores synthetic mouse events after upload.
            // Fallback 1: DOM click on the exact send button.
            let _ = self.eval_json(r#"
                const b = document.querySelector('button[data-testid="send-button"], #composer-submit-button');
                if (b) { b.click(); return {ok:true, method:'dom-click'}; }
                return {ok:false};
            "#);
            sleep(Duration::from_secs(2));
        }
        if self.composer_has_text()? {
            // Fallback 2: focus composer and submit with Enter.
            let _ = self.eval_json(r#"const el=document.querySelector('#prompt-textarea'); if(el) el.focus(); return {ok:!!el};"#);
            self.cmd("Input.dispatchKeyEvent", json!({"type":"keyDown","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"code":"Enter","key":"Enter"}))?;
            self.cmd("Input.dispatchKeyEvent", json!({"type":"keyUp","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"code":"Enter","key":"Enter"}))?;
            sleep(Duration::from_secs(2));
        }
        if self.composer_has_text()? {
            return Err(anyhow!(
                "send not accepted: composer still has text after mouse/dom/enter submit attempts"
            ));
        }
        Ok(())
    }
    fn composer_has_text(&mut self) -> Result<bool> {
        let st = self.eval_json(
            r#"
            const el=document.querySelector('#prompt-textarea');
            const txt=(el?.innerText||el?.textContent||'').trim();
            return {hasText: txt.length > 0, len: txt.length};
        "#,
        )?;
        Ok(st.get("hasText").and_then(|v| v.as_bool()).unwrap_or(false))
    }
}

fn main() {
    let started = Instant::now();
    let cli = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            print_help();
            process::exit(2);
        }
    };
    let result = match run(&cli, started) {
        Ok(out) => out,
        Err(e) => JsonOut {
            ok: false,
            command: command_name(&cli.command),
            out: None,
            width: None,
            height: None,
            content_type: None,
            conversation_url: None,
            elapsed_ms: started.elapsed().as_millis(),
            error: Some(format!("{:#}", e)),
        },
    };
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    if !result.ok {
        process::exit(1);
    }
}

fn run(cli: &Cli, started: Instant) -> Result<JsonOut> {
    ensure_chrome(&cli.cdp)?;
    match &cli.command {
        Command::Generate {
            prompt,
            prompt_file,
            prompt_args,
            images,
            out,
            timeout_sec,
        } => {
            let prompt = resolve_prompt(prompt, prompt_file, prompt_args)?;
            let tab = new_tab(&cli.cdp, "https://chatgpt.com/")?;
            let mut page = CdpPage::connect(&tab.ws)?;
            page.bring_to_front()?;
            wait_logged_in_and_composer(&mut page, Duration::from_secs(60))?;
            if !images.is_empty() {
                page.upload_files(images)?;
                sleep(Duration::from_secs(6));
            }
            let baseline = image_status(&mut page)?;
            page.insert_prompt(&prompt)?;
            page.click_send()?;
            let final_status = wait_for_generated_image(
                &mut page,
                baseline.latest_src(),
                Duration::from_secs(*timeout_sec),
            )?;
            let output_path = out
                .clone()
                .unwrap_or_else(|| default_out("generated", "png"));
            let extracted = extract_latest_generated(&mut page, &output_path)?;
            Ok(JsonOut {
                ok: true,
                command: "generate".into(),
                out: Some(output_path.to_string_lossy().to_string()),
                width: Some(extracted.width),
                height: Some(extracted.height),
                content_type: Some(extracted.content_type),
                conversation_url: Some(final_status.url),
                elapsed_ms: started.elapsed().as_millis(),
                error: None,
            })
        }
        Command::Edit {
            url,
            prompt,
            prompt_file,
            prompt_args,
            out,
            timeout_sec,
        } => {
            let prompt = resolve_prompt(prompt, prompt_file, prompt_args)?;
            let tab = new_tab(&cli.cdp, url)?;
            let mut page = CdpPage::connect(&tab.ws)?;
            page.bring_to_front()?;
            wait_logged_in_and_composer(&mut page, Duration::from_secs(60))?;
            let baseline = image_status(&mut page)?;
            page.insert_prompt(&prompt)?;
            page.click_send()?;
            let final_status = wait_for_generated_image(
                &mut page,
                baseline.latest_src(),
                Duration::from_secs(*timeout_sec),
            )?;
            let output_path = out.clone().unwrap_or_else(|| default_out("edited", "png"));
            let extracted = extract_latest_generated(&mut page, &output_path)?;
            Ok(JsonOut {
                ok: true,
                command: "edit".into(),
                out: Some(output_path.to_string_lossy().to_string()),
                width: Some(extracted.width),
                height: Some(extracted.height),
                content_type: Some(extracted.content_type),
                conversation_url: Some(final_status.url),
                elapsed_ms: started.elapsed().as_millis(),
                error: None,
            })
        }
        Command::Extract {
            url,
            out,
            timeout_sec,
        } => {
            let tab = if let Some(url) = url {
                new_tab(&cli.cdp, url)?
            } else {
                find_chatgpt_conversation_tab(&cli.cdp)?
            };
            let mut page = CdpPage::connect(&tab.ws)?;
            page.bring_to_front()?;
            wait_for_existing_generated_image(&mut page, Duration::from_secs(*timeout_sec))?;
            let output_path = out
                .clone()
                .unwrap_or_else(|| default_out("extracted", "png"));
            let extracted = extract_latest_generated(&mut page, &output_path)?;
            let url = current_url(&mut page).unwrap_or(tab.url);
            Ok(JsonOut {
                ok: true,
                command: "extract".into(),
                out: Some(output_path.to_string_lossy().to_string()),
                width: Some(extracted.width),
                height: Some(extracted.height),
                content_type: Some(extracted.content_type),
                conversation_url: Some(url),
                elapsed_ms: started.elapsed().as_millis(),
                error: None,
            })
        }
    }
}

fn command_name(command: &Command) -> String {
    match command {
        Command::Generate { .. } => "generate".into(),
        Command::Edit { .. } => "edit".into(),
        Command::Extract { .. } => "extract".into(),
    }
}
fn ensure_chrome(cdp: &str) -> Result<()> {
    if ureq::get(&format!("{}/json/version", cdp.trim_end_matches('/')))
        .call()
        .is_ok()
    {
        return Ok(());
    }
    let script = "/home/agent/.local/opt/chrome-desktop/start.sh";
    if Path::new(script).exists() {
        let _ = process::Command::new(script)
            .arg("1920x1080")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        sleep(Duration::from_secs(3));
    }
    ureq::get(&format!("{}/json/version", cdp.trim_end_matches('/')))
        .call()
        .context("Chrome CDP not reachable")?;
    Ok(())
}
fn get_tabs(cdp: &str) -> Result<Vec<Tab>> {
    let v: Value = ureq::get(&format!("{}/json", cdp.trim_end_matches('/')))
        .call()?
        .into_json()?;
    Ok(v.as_array()
        .ok_or_else(|| anyhow!("/json not array"))?
        .iter()
        .filter_map(|t| {
            Some(Tab {
                url: t.get("url")?.as_str()?.to_string(),
                ws: t.get("webSocketDebuggerUrl")?.as_str()?.to_string(),
            })
        })
        .collect())
}
fn new_tab(cdp: &str, target_url: &str) -> Result<Tab> {
    let v: Value = ureq::put(&format!(
        "{}/json/new?{}",
        cdp.trim_end_matches('/'),
        target_url
    ))
    .call()?
    .into_json()?;
    Ok(Tab {
        url: v
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or(target_url)
            .to_string(),
        ws: v
            .get("webSocketDebuggerUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("new tab missing ws: {v}"))?
            .to_string(),
    })
}
fn find_chatgpt_conversation_tab(cdp: &str) -> Result<Tab> {
    get_tabs(cdp)?
        .into_iter()
        .find(|t| t.url.contains("chatgpt.com/c/"))
        .ok_or_else(|| anyhow!("No ChatGPT conversation tab found"))
}
fn wait_logged_in_and_composer(page: &mut CdpPage, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        let st=page.eval_json(r#"const bodyText=document.body?.innerText||''; return {loggedIn:!bodyText.includes('登录以获取')&&!bodyText.includes('Log in to get'),hasComposer:!!document.querySelector('#prompt-textarea'),text:bodyText.slice(0,300)};"#)?;
        if st
            .get("loggedIn")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && st
                .get("hasComposer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            return Ok(());
        }
        sleep(Duration::from_secs(2));
    }
    Err(anyhow!("ChatGPT composer/login not ready"))
}
#[derive(Debug, Clone)]
struct ImageStatus {
    url: String,
    has_stop: bool,
    generated: Vec<ImageMeta>,
    body_tail: String,
}
#[derive(Debug, Clone)]
struct ImageMeta {
    src: String,
}
impl ImageStatus {
    fn latest_src(&self) -> Option<String> {
        self.generated.last().map(|m| m.src.clone())
    }
}
fn image_status(page: &mut CdpPage) -> Result<ImageStatus> {
    let v=page.eval_json(r#"
        const buttons=[...document.querySelectorAll('button')];
        const hasStop=buttons.some(b=>/stop-button|停止生成|停止回答|Stop generating/i.test([b.getAttribute('aria-label'),b.getAttribute('data-testid'),b.innerText].filter(Boolean).join(' ')));
        const imgs=[...document.querySelectorAll('img')].map((img,idx)=>({idx,src:img.currentSrc||img.src||'',width:img.naturalWidth||0,height:img.naturalHeight||0,alt:img.alt||''})).filter(x=>x.width>=256||x.height>=256);
        const generated=imgs.filter(x=>{const alt=x.alt||''; if(/已生成|generated/i.test(alt)) return true; if(/avatar-reference|reference|\.png|\.jpg|\.jpeg|个人资料图片/i.test(alt)) return false; return x.src.includes('/backend-api/estuary/content')&&x.width>=512&&x.height>=512;});
        return {url:location.href,hasStop,generated,bodyTail:(document.body?.innerText||'').slice(-1200)};
    "#)?;
    let generated = v
        .get("generated")
        .and_then(|x| x.as_array())
        .unwrap_or(&vec![])
        .iter()
        .filter_map(|m| {
            Some(ImageMeta {
                src: m.get("src")?.as_str()?.to_string(),
            })
        })
        .collect();
    Ok(ImageStatus {
        url: v
            .get("url")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        has_stop: v.get("hasStop").and_then(|x| x.as_bool()).unwrap_or(false),
        generated,
        body_tail: v
            .get("bodyTail")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

fn wait_for_existing_generated_image(page: &mut CdpPage, timeout: Duration) -> Result<ImageStatus> {
    let start = Instant::now();
    let mut last = image_status(page)?;
    while start.elapsed() < timeout {
        if !last.generated.is_empty() {
            return Ok(last);
        }
        sleep(Duration::from_secs(2));
        last = image_status(page)?;
    }
    Err(anyhow!(
        "Timed out waiting for existing generated image. tail={}",
        last.body_tail
    ))
}

fn wait_for_generated_image(
    page: &mut CdpPage,
    baseline_src: Option<String>,
    timeout: Duration,
) -> Result<ImageStatus> {
    let start = Instant::now();
    let mut saw_stop = false;
    let mut stop_disappeared_at: Option<Instant> = None;
    let mut last = image_status(page)?;
    while start.elapsed() < timeout {
        sleep(Duration::from_secs(2));
        last = image_status(page)?;
        if last.has_stop {
            saw_stop = true;
            stop_disappeared_at = None; // reset if stop reappears
        }
        let latest = last.latest_src();
        let has_new = latest.is_some() && latest != baseline_src;
        if has_new && !last.has_stop && (saw_stop || start.elapsed() > Duration::from_secs(20)) {
            return Ok(last);
        }
        // Early exit: ChatGPT stopped but produced no image — wait 6s debounce then fail fast
        if saw_stop && !last.has_stop && last.generated.is_empty() {
            if stop_disappeared_at.is_none() {
                stop_disappeared_at = Some(Instant::now());
            }
            if stop_disappeared_at.unwrap().elapsed() > Duration::from_secs(6) {
                return Err(anyhow!(
                    "ChatGPT stopped without generating any image (early exit after stop detected). tail={}",
                    last.body_tail
                ));
            }
        }
    }
    Err(anyhow!("Timed out waiting for generated image. saw_stop={}, has_stop={}, generated_count={}, tail={}",saw_stop,last.has_stop,last.generated.len(),last.body_tail))
}
struct Extracted {
    width: u64,
    height: u64,
    content_type: String,
}
fn extract_latest_generated(page: &mut CdpPage, out: &Path) -> Result<Extracted> {
    let js = r#"
        const imgs=[...document.querySelectorAll('img')].map((img,idx)=>({idx,src:img.currentSrc||img.src||'',width:img.naturalWidth||0,height:img.naturalHeight||0,alt:img.alt||''})).filter(x=>x.width>=256||x.height>=256);
        let generated=imgs.filter(x=>/已生成|generated/i.test(x.alt||''));
        if(generated.length===0){generated=imgs.filter(x=>x.src.includes('/backend-api/estuary/content')&&!/avatar-reference|reference|\.png|\.jpg|\.jpeg|个人资料图片/i.test(x.alt||'')&&x.width>=512&&x.height>=512);}
        const target=generated[generated.length-1]; if(!target) return JSON.stringify({ok:false,error:'no generated image',imgs});
        const resp=await fetch(target.src,{credentials:'include'}); if(!resp.ok) return JSON.stringify({ok:false,error:'fetch failed '+resp.status});
        const contentType=resp.headers.get('content-type')||'image/png'; const ab=await resp.arrayBuffer(); const bytes=new Uint8Array(ab); let binary=''; for(let i=0;i<bytes.length;i+=0x8000){binary+=String.fromCharCode(...bytes.subarray(i,i+0x8000));}
        return JSON.stringify({ok:true,b64:btoa(binary),contentType,width:target.width,height:target.height,alt:target.alt});
    "#;
    let v = page.eval_json_async(js)?;
    if !v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Err(anyhow!("extract failed: {v}"));
    }
    let bytes = STANDARD.decode(
        v.get("b64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| anyhow!("missing b64"))?,
    )?;
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).ok();
    }
    let mut f = fs::File::create(out)?;
    f.write_all(&bytes)?;
    Ok(Extracted {
        width: v.get("width").and_then(|x| x.as_u64()).unwrap_or(0),
        height: v.get("height").and_then(|x| x.as_u64()).unwrap_or(0),
        content_type: v
            .get("contentType")
            .and_then(|x| x.as_str())
            .unwrap_or("image/png")
            .to_string(),
    })
}
fn current_url(page: &mut CdpPage) -> Result<String> {
    let v = page.eval_json("return {url:location.href};")?;
    Ok(v.get("url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string())
}
fn resolve_prompt(
    prompt: &Option<String>,
    file: &Option<PathBuf>,
    args: &[String],
) -> Result<String> {
    if let Some(p) = prompt {
        return Ok(p.clone());
    }
    if let Some(path) = file {
        return Ok(fs::read_to_string(path)?);
    }
    if !args.is_empty() {
        return Ok(args.join(" "));
    }
    Err(anyhow!("Prompt required"))
}
fn default_out(prefix: &str, ext: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    PathBuf::from(format!("/tmp/cdper-gpt-image-{prefix}-{ts}.{ext}"))
}
fn absolutize(p: &Path) -> Result<PathBuf> {
    let path = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()?.join(p)
    };
    if !path.exists() {
        return Err(anyhow!("file not found: {}", path.display()));
    }
    Ok(path)
}
