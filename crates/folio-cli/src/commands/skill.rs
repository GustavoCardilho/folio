use crate::commands::{print_json, CliError};
use clap::Args;
use serde::Serialize;

#[derive(Args)]
pub struct SkillArgs {
    /// Print one JSON object to stdout instead of raw Markdown.
    #[arg(long)]
    pub json: bool,
}

#[derive(Serialize)]
struct SkillJsonOutput<'a> {
    ok: bool,
    name: &'a str,
    content: &'a str,
}

pub fn run(args: SkillArgs) -> Result<(), CliError> {
    if args.json {
        print_json(&SkillJsonOutput {
            ok: true,
            name: "folio",
            content: folio_cli::SKILL_MD,
        })?;
    } else {
        print!("{}", folio_cli::SKILL_MD);
    }
    Ok(())
}
