//! Runs the Python image engine (`folio-images`) through `uv`.

use folio_core::figures::{parse_report, FigureReport};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Where the engine's uv project lives, in priority order:
/// `FOLIO_PY_ENGINE`, config `python_engine`, then the source checkout this
/// binary was built from.
pub fn locate(config_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FOLIO_PY_ENGINE") {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = config_dir {
        return Some(p.to_path_buf());
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
    built.join("pyproject.toml").is_file().then(|| built.canonicalize().unwrap_or(built))
}

/// A running engine process. Started before text extraction so both run at
/// the same time.
pub struct Pending {
    child: Child,
}

pub fn spawn(engine_dir: &Path, pdf: &Path, out_dir: &Path) -> std::io::Result<Pending> {
    let child = Command::new("uv")
        .arg("run")
        .arg("--quiet")
        .arg("--project")
        .arg(engine_dir)
        .arg("folio-images")
        .arg(pdf)
        .arg("--out")
        .arg(out_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    Ok(Pending { child })
}

impl Pending {
    pub fn wait(self) -> Result<FigureReport, String> {
        let out = self.child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("image engine failed: {}", err.trim()));
        }
        parse_report(&String::from_utf8_lossy(&out.stdout)).map_err(|e| e.to_string())
    }
}
