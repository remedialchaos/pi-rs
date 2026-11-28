//! Process environment changes before the Tokio runtime starts.

use pi_rs_coding_agent::config;

pub fn prepare(args: Vec<String>) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = Vec::new();
    let mut dir = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            rest.push(arg);
            rest.extend(args);
            break;
        }
        if arg == "--agent-dir" {
            dir = Some(
                args.next()
                    .filter(|dir| !dir.is_empty())
                    .ok_or("--agent-dir requires a directory")?,
            );
        } else {
            rest.push(arg);
        }
    }
    let dir = dir
        .map(|dir| {
            let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
            config::resolve_path(&dir, &cwd, true)
        })
        .transpose()?;
    let token = std::env::var("OSC7577_TOKEN")
        .ok()
        .filter(|token| !token.is_empty());
    #[expect(
        unsafe_code,
        reason = "environment is configured once on the main thread before the runtime starts"
    )]
    // SAFETY: main calls this before setup, spawning threads or creating the runtime.
    unsafe {
        if let Some(dir) = dir {
            std::env::set_var(config::ENV_AGENT_DIR, dir);
        }
        std::env::remove_var("OSC7577_TOKEN");
    }
    Ok((rest, token))
}
