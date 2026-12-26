//! CLI entry point with a single error boundary (same surface as the Python v4 CLI).

use memcore::json::{py_pretty, J};
use memcore::mcp;
use memcore::store::BrainStore;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => std::process::exit(code),
        Err(msg) => {
            let nl = if cfg!(windows) { "\r\n" } else { "\n" };
            eprint!("error: {}{}", msg, nl);
            std::process::exit(1);
        }
    }
}

fn usage() -> &'static str {
    "usage: memcore [-h] [--brain BRAIN]\n               {mcp,rebuild,doctor,brief,graduate,decay,read,save,forget} ...\n\nMemCore Personal Brain CLI"
}

fn print_j(j: &J) {
    println!("{}", py_pretty(j));
}

struct Opts {
    map: Vec<(String, String)>,
    flags: Vec<String>,
}

/// Parse `--key value`, `--key=value` and bare `--flag` options. Keys are
/// stored without the leading dashes (`project`, not `--project`).
fn parse_opts(args: &[String], value_keys: &[&str], flag_keys: &[&str]) -> Result<Opts, String> {
    let mut map = Vec::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let Some(body) = a.strip_prefix("--") else {
            return Err(format!("unrecognized arguments: {}", a));
        };
        if let Some(eq) = body.find('=') {
            let (k, v) = body.split_at(eq);
            if value_keys.contains(&k) {
                map.push((k.to_string(), v[1..].to_string()));
                i += 1;
                continue;
            }
            return Err(format!("unrecognized arguments: {}", a));
        }
        if flag_keys.contains(&body) {
            flags.push(body.to_string());
            i += 1;
            continue;
        }
        if value_keys.contains(&body) {
            if i + 1 >= args.len() {
                return Err(format!("argument --{}: expected one argument", body));
            }
            map.push((body.to_string(), args[i + 1].clone()));
            i += 2;
            continue;
        }
        return Err(format!("unrecognized arguments: {}", a));
    }
    Ok(Opts { map, flags })
}

impl Opts {
    fn get(&self, k: &str) -> Option<&str> {
        self.map
            .iter()
            .rev()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }

    fn get_all(&self, k: &str) -> Vec<String> {
        self.map
            .iter()
            .filter(|(key, _)| key == k)
            .flat_map(|(_, v)| v.split(','))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn req(&self, k: &str) -> Result<String, String> {
        self.get(k)
            .map(|s| s.to_string())
            .ok_or_else(|| format!("the following arguments are required: --{}", k))
    }

    fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }

    fn int(&self, k: &str, default: i64) -> Result<i64, String> {
        match self.get(k) {
            None => Ok(default),
            Some(v) => v
                .parse::<i64>()
                .map_err(|_| format!("argument --{}: invalid int value: '{}'", k, v)),
        }
    }
}

fn run(args: &[String]) -> Result<i32, String> {
    let mut brain: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--brain" {
            if i + 1 >= args.len() {
                return Err("argument --brain: expected one argument".to_string());
            }
            brain = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if let Some(v) = a.strip_prefix("--brain=") {
            brain = Some(PathBuf::from(v));
            i += 1;
        } else if a == "-h" || a == "--help" {
            println!("{}", usage());
            return Ok(0);
        } else {
            break;
        }
    }
    if i >= args.len() {
        return Err("the following arguments are required: cmd".to_string());
    }
    let cmd = args[i].as_str();
    let rest = &args[i + 1..];

    match cmd {
        "mcp" => {
            if !rest.is_empty() {
                return Err(format!("unrecognized arguments: {}", rest.join(" ")));
            }
            mcp::serve_stdio(brain)?;
            Ok(0)
        }
        "rebuild" => {
            let _ = parse_opts(rest, &[], &[])?;
            let st = BrainStore::new(brain);
            let (cards, scopes) = st.rebuild()?;
            print_j(&J::obj(vec![
                ("cards_indexed", J::Int(cards as i64)),
                ("scopes", J::Int(scopes as i64)),
            ]));
            Ok(0)
        }
        "doctor" => {
            let _ = parse_opts(rest, &[], &[])?;
            let st = BrainStore::new(brain);
            print_j(&st.doctor()?);
            Ok(0)
        }
        "brief" => {
            let o = parse_opts(rest, &["project", "limit", "format"], &[])?;
            let limit = o.int("limit", 5)?;
            let format = o.get("format").unwrap_or("json");
            let st = BrainStore::new(brain);
            match format {
                "json" => {
                    print_j(&st.brief(o.get("project"), limit)?);
                    Ok(0)
                }
                "agy" => {
                    use std::io::Read;
                    let mut stdin_buf = String::new();
                    let _ = std::io::stdin().read_to_string(&mut stdin_buf);
                    let out = st.brief_agy(o.get("project"), limit, &stdin_buf)?;
                    println!("{}", memcore::json::py_compact(&out));
                    Ok(0)
                }
                other => Err(format!(
                    "argument --format: invalid choice: '{}' (choose from 'json', 'agy')",
                    other
                )),
            }
        }
        "graduate" => {
            let o = parse_opts(rest, &["min-recalls"], &[])?;
            let min = o.int("min-recalls", 20)?;
            let st = BrainStore::new(brain);
            print_j(&st.graduate(min)?);
            Ok(0)
        }
        "decay" => {
            let o = parse_opts(rest, &["days"], &["dry-run", "force"])?;
            let days = o.int("days", 60)?;
            let st = BrainStore::new(brain);
            print_j(&st.decay(days, o.has("dry-run"), o.has("force"))?);
            Ok(0)
        }
        "read" => {
            let o = parse_opts(rest, &["project", "query", "slug", "limit"], &["compact"])?;
            let limit = o.int("limit", 8)?;
            let st = BrainStore::new(brain);
            print_j(&st.read_opts(
                o.get("project"),
                o.get("query"),
                o.get("slug"),
                limit,
                o.has("compact"),
            )?);
            Ok(0)
        }
        "save" => {
            let o = parse_opts(
                rest,
                &[
                    "project",
                    "slug",
                    "type",
                    "when",
                    "content",
                    "source-file",
                    "supersedes",
                    "related",
                ],
                &[],
            )?;
            let st = BrainStore::new(brain);
            let related = o.get_all("related");
            print_j(&st.save_with_links(
                &o.req("project")?,
                &o.req("slug")?,
                &o.req("type")?,
                &o.req("content")?,
                &o.req("when")?,
                o.get("source-file").unwrap_or(""),
                o.get("supersedes").unwrap_or(""),
                &related,
            )?);
            Ok(0)
        }
        "forget" => {
            let o = parse_opts(rest, &["project", "slug", "reason"], &[])?;
            let st = BrainStore::new(brain);
            print_j(&st.forget(&o.req("project")?, &o.req("slug")?, &o.req("reason")?)?);
            Ok(0)
        }
        other => Err(format!(
            "argument cmd: invalid choice: '{}' (choose from 'mcp', 'rebuild', 'doctor', 'brief', 'graduate', 'decay', 'read', 'save', 'forget')",
            other
        )),
    }
}
