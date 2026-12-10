//! `sigmaray models ...`: local AI model management.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Instant;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::json;
use sigmaray_ai::AiServices;
use sigmaray_core::{Error, Result};
use sigmaray_sdk::Services;

use crate::{Global, print_json};

pub fn command() -> Command {
    let id = || Arg::new("id").required(true).value_name("MODEL");
    Command::new("models")
        .about("Manage local AI models (downloaded on demand, license recorded)")
        .subcommand_required(true)
        .subcommand(
            Command::new("list")
                .about("Available models with license, size and install state")
                .arg(Arg::new("task").long("task").value_name("TASK").help("Only depth, upscale, inpaint, ..."))
                .arg(Arg::new("installed").long("installed").action(ArgAction::SetTrue).help("Only installed models"))
                .arg(Arg::new("all").long("all").action(ArgAction::SetTrue).help("Also show reviewed models that are not offered, and why")),
        )
        .subcommand(Command::new("info").about("Details of one model").arg(id()))
        .subcommand(
            Command::new("install")
                .about("Download models and verify their SHA-256")
                .arg(Arg::new("id").value_name("MODEL").num_args(0..))
                .arg(Arg::new("defaults").long("defaults").action(ArgAction::SetTrue).help("Install the default model of every task")),
        )
        .subcommand(Command::new("import").about("Install a local ONNX file (exported or offline models)").arg(id()).arg(Arg::new("file").required(true).value_name("FILE")))
        .subcommand(Command::new("verify").about("Re-check installed files against their recorded hashes").arg(Arg::new("id").value_name("MODEL").num_args(0..)))
        .subcommand(Command::new("remove").about("Delete an installed model").arg(id()))
        .subcommand(Command::new("dir").about("Print the model folder (SIGMARAY_MODEL_DIR)"))
}

fn progress_printer(g: &Global, id: &str) -> impl Fn(u64, Option<u64>) {
    let show = !g.quiet && !g.json && std::io::stderr().is_terminal();
    let events = g.events;
    let id = id.to_string();
    let start = Instant::now();
    let last = std::sync::Mutex::new(Instant::now() - std::time::Duration::from_secs(1));
    move |done, total| {
        let mut l = last.lock().unwrap();
        if l.elapsed().as_millis() < 200 && total != Some(done) {
            return;
        }
        *l = Instant::now();
        let mb = done as f64 / 1e6;
        let speed = mb / start.elapsed().as_secs_f64().max(1e-3);
        if events {
            eprintln!("{}", json!({ "event": "download_progress", "model": id, "bytes": done, "total": total }));
        } else if show {
            match total {
                Some(t) => eprint!("\r  {id}: {mb:.1} / {:.1} MB ({:.0}%)  {speed:.1} MB/s   ", t as f64 / 1e6, done as f64 / t as f64 * 100.0),
                None => eprint!("\r  {id}: {mb:.1} MB  {speed:.1} MB/s   "),
            }
            let _ = std::io::stderr().flush();
        }
    }
}

pub fn run(ai: &AiServices, g: &Global, m: &ArgMatches) -> Result<()> {
    let mgr = ai.manager();
    let (name, sub) = m.subcommand().expect("subcommand required");
    match name {
        "list" => {
            let task = sub.get_one::<String>("task");
            let models: Vec<_> = mgr
                .list()
                .into_iter()
                .filter(|i| task.is_none_or(|t| &i.task == t))
                .filter(|i| !sub.get_flag("installed") || i.installed)
                .map(|i| {
                    let e = mgr.entry(&i.id);
                    let mut v = serde_json::to_value(&i).unwrap_or_default();
                    v["default"] = json!(e.as_ref().is_some_and(|e| e.default));
                    if let Some(x) = e.as_ref().and_then(|e| e.export.clone()) {
                        v["export"] = json!(x);
                    }
                    v
                })
                .collect();
            if g.json {
                let mut out = json!({ "models": models, "models_dir": mgr.dir(), "execution_provider": ai.models().execution_provider() });
                if sub.get_flag("all") {
                    out["excluded"] = json!(mgr.catalog().excluded);
                    out["allowed_not_integrated"] = json!(mgr.catalog().allowed_not_integrated);
                }
                print_json(&out);
                return Ok(());
            }
            println!("{:<26} {:<8} {:<14} {:>8}  STATUS", "MODEL", "TASK", "LICENSE", "SIZE");
            for v in &models {
                let size = v["size_mb"].as_f64().map(|s| format!("{s:.0} MB")).unwrap_or_default();
                let status = if v["installed"] == true {
                    "installed".to_string()
                } else if v.get("export").is_some() {
                    "export + import".to_string()
                } else {
                    "available".to_string()
                };
                let default = if v["default"] == true { " (default)" } else { "" };
                println!("{:<26} {:<8} {:<14} {size:>8}  {status}{default}", v["id"].as_str().unwrap_or(""), v["task"].as_str().unwrap_or(""), v["license"].as_str().unwrap_or(""));
            }
            if sub.get_flag("all") {
                println!("\nNot offered (reviewed):");
                for x in &mgr.catalog().excluded {
                    println!("  {:<36} {}{}: {}", x.name, x.license, if x.plugin_only { ", plugin only" } else { "" }, x.reason);
                }
            }
            println!("\nfolder: {}", mgr.dir().display());
            Ok(())
        }
        "info" => {
            let id = sub.get_one::<String>("id").unwrap();
            let e = mgr.entry(id).ok_or_else(|| Error::NotFound(format!("unknown model '{id}'")))?;
            let mut v = serde_json::to_value(&e)?;
            v["installed"] = json!(mgr.installed_path(id).is_some());
            v["path"] = json!(mgr.installed_path(id));
            v["installed_info"] = json!(mgr.installed_info(id));
            if g.json {
                print_json(&v);
            } else {
                println!("{} ({})", e.name, e.id);
                println!("  task:     {}", e.task);
                println!("  license:  {} (commercial use: {})", e.license, if e.commercial_use { "yes" } else { "no" });
                if !e.homepage.is_empty() {
                    println!("  upstream: {}", e.homepage);
                }
                match (&e.url, &e.export) {
                    (Some(u), _) => println!("  download: {u}"),
                    (None, Some(x)) => println!("  export:   {x}"),
                    _ => {}
                }
                match mgr.installed_info(id) {
                    Some(i) => println!("  installed: sha256 {}{}", i.sha256, if i.trusted_on_first_use { " (trusted on first use)" } else { " (pinned)" }),
                    None => println!("  installed: no"),
                }
                if !e.notes.is_empty() {
                    println!("  notes:    {}", e.notes);
                }
            }
            Ok(())
        }
        "install" => {
            let mut ids: Vec<String> = sub.get_many::<String>("id").map(|v| v.cloned().collect()).unwrap_or_default();
            if sub.get_flag("defaults") {
                for task in ["depth", "upscale", "inpaint"] {
                    if let Some(e) = mgr.catalog().default_for(task) {
                        ids.push(e.id.clone());
                    }
                }
            }
            if ids.is_empty() {
                return Err(Error::params("name models to install or pass --defaults (see `sigmaray models list`)"));
            }
            let mut results = vec![];
            for id in &ids {
                if let Some(p) = mgr.installed_path(id) {
                    results.push(json!({ "id": id, "path": p, "already_installed": true }));
                    continue;
                }
                let path = mgr.install(id, &progress_printer(g, id), &|| false);
                if !g.quiet && !g.json && std::io::stderr().is_terminal() {
                    eprintln!();
                }
                let path = path?;
                let info = mgr.installed_info(id);
                if !g.json && !g.quiet {
                    println!("installed {id} -> {}", path.display());
                }
                results.push(json!({ "id": id, "path": path, "sha256": info.map(|i| i.sha256) }));
            }
            if g.json {
                print_json(&json!({ "ok": true, "installed": results }));
            }
            Ok(())
        }
        "import" => {
            let id = sub.get_one::<String>("id").unwrap();
            let file = PathBuf::from(sub.get_one::<String>("file").unwrap());
            let path = mgr.import(id, &file)?;
            let info = mgr.installed_info(id);
            if g.json {
                print_json(&json!({ "ok": true, "id": id, "path": path, "sha256": info.map(|i| i.sha256) }));
            } else if !g.quiet {
                println!("imported {id} -> {}", path.display());
            }
            Ok(())
        }
        "verify" => {
            let ids: Vec<String> = match sub.get_many::<String>("id") {
                Some(v) => v.cloned().collect(),
                None => mgr.list().into_iter().filter(|i| i.installed).map(|i| i.id).collect(),
            };
            let mut report = vec![];
            let mut ok = true;
            for id in &ids {
                match mgr.verify(id) {
                    Ok(h) => report.push(json!({ "id": id, "ok": true, "sha256": h })),
                    Err(e) => {
                        ok = false;
                        report.push(json!({ "id": id, "ok": false, "error": e.to_string() }));
                    }
                }
            }
            if g.json {
                print_json(&json!({ "ok": ok, "models": report }));
                if !ok {
                    std::process::exit(sigmaray_api::ExitCode::Input as i32);
                }
            } else {
                for r in &report {
                    println!("{:<26} {}", r["id"].as_str().unwrap_or(""), if r["ok"] == true { "ok".to_string() } else { r["error"].as_str().unwrap_or("").to_string() });
                }
            }
            if ok { Ok(()) } else { Err(Error::input("some models failed verification")) }
        }
        "remove" => {
            let id = sub.get_one::<String>("id").unwrap();
            mgr.remove(id)?;
            if g.json {
                print_json(&json!({ "ok": true, "id": id, "action": "removed" }));
            } else if !g.quiet {
                println!("removed {id}");
            }
            Ok(())
        }
        "dir" => {
            if g.json {
                print_json(&json!({ "models_dir": mgr.dir() }));
            } else {
                println!("{}", mgr.dir().display());
            }
            Ok(())
        }
        _ => unreachable!(),
    }
}
