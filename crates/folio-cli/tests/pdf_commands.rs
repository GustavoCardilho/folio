//! End-to-end binary tests for all 10 new PDF & note CLI commands:
//! `split`, `protect`, `unlock`, `rotate`, `organize`, `watermark`, `number`,
//! `info`, `text`, and `note`.

use folio_cli::live::{JobOrigin, JobPhase, LiveFile, LivePayload};
use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
use mupdf::{Colorspace, ImageFormat, Pixel, Pixmap};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn folio_cmd(live_dir: &Path, config_root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_folio"));
    cmd.env("FOLIO_LIVE_DIR", live_dir)
        .env("XDG_CONFIG_HOME", config_root)
        .env("APPDATA", config_root)
        .env_remove("FOLIO_AGENT")
        .env_remove("FOLIO_ORIGIN")
        .stdin(Stdio::null());
    cmd
}

fn run_with_stdin(mut cmd: Command, stdin_bytes: &[u8]) -> Output {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn folio binary");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_bytes)
        .unwrap();
    child.wait_with_output().unwrap()
}

fn parse_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    assert!(
        !trimmed.contains('\n'),
        "expected one JSON object on stdout, got:\n{text}\nstderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_str(trimmed).unwrap_or_else(|e| {
        panic!(
            "invalid JSON on stdout: {e}\nstdout: {text}\nstderr: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn write_three_page_pdf(path: &Path) {
    let stream = |words: &str| {
        let s = format!("BT /F1 12 Tf 72 500 Td ({words}) Tj ET");
        format!("<< /Length {} >>\nstream\n{s}\nendstream", s.len())
    };
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 /MediaBox [0 0 400 600] >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            .to_string(),
        stream("Alpha Page One"),
        "<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            .to_string(),
        stream("Beta Page Two"),
        "<< /Type /Page /Parent 2 0 R /Contents 9 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            .to_string(),
        stream("Gamma Page Three"),
    ];
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let xref = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    data.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    fs::write(path, data).unwrap();
}

fn make_png(path: &Path) {
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 32, 16, false).unwrap();
    pixmap.clear_with(255).unwrap();
    for y in 0..16 {
        for x in 0..32 {
            pixmap.set_pixel(x, y, Pixel::rgb(215, 74, 33)).unwrap();
        }
    }
    let mut bytes = Vec::new();
    pixmap.write_to(&mut bytes, ImageFormat::PNG).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn info_and_text_handle_plain_locked_restricted_and_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");

    // 1. info on plain fixture
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("info")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["encryption"], "none");
    assert_eq!(j["signed"], false);
    assert!(j["pages"].as_u64().unwrap() >= 1);
    assert!(!j["page_sizes"].as_array().unwrap().is_empty());

    // 2. Create locked and owner-restricted PDFs
    let plain = dir.path().join("Relatório — Ação.pdf");
    write_three_page_pdf(&plain);
    let locked = dir.path().join("trancado.pdf");
    let secret = "café-senha-🔑";
    let pw_file = dir.path().join("pw.txt");
    fs::write(&pw_file, format!("{secret}\n")).unwrap();

    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("protect")
        .arg(&plain)
        .arg("--output")
        .arg(&locked)
        .arg("--password-file")
        .arg(&pw_file)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let restricted = dir.path().join("restrito.pdf");
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256)
        .set_owner_password("dono-1234")
        .set_user_password("");
    PdfDocument::open(plain.to_str().unwrap())
        .unwrap()
        .save_with_options(restricted.to_str().unwrap(), opts)
        .unwrap();

    // 3. info works on locked file WITHOUT password and WITHOUT hanging!
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("info")
        .arg(&locked)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["encryption"], "locked");
    assert!(j["bytes"].as_u64().unwrap() > 0);

    // 4. info on restricted file reports "restricted"
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("info")
        .arg(&restricted)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success());
    let j = parse_json(&out);
    assert_eq!(j["encryption"], "restricted");
    assert_eq!(j["pages"], 3);

    // 5. text on locked file without password and without terminal fails immediately with "encrypted"
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("text")
        .arg(&locked)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let j = parse_json(&out);
    assert_eq!(j["ok"], false);
    assert_eq!(j["error"]["code"], "encrypted");

    // 6. text on locked file with --password-stdin and --pages succeeds
    let mut cmd = folio_cmd(&live_dir, &cfg_dir);
    cmd.arg("text")
        .arg(&locked)
        .arg("--pages")
        .arg("1, 3")
        .arg("--password-stdin")
        .arg("--json");
    let out = run_with_stdin(cmd, format!("{secret}\n").as_bytes());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["total_pages"], 3);
    assert_eq!(j["truncated"], false);
    assert_eq!(j["pages"].as_array().unwrap().len(), 2);
    assert!(j["pages"][0]["text"].as_str().unwrap().contains("Alpha"));
    assert!(j["pages"][1]["text"].as_str().unwrap().contains("Gamma"));

    // 7. text truncation with --max-chars sets truncated: true
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("text")
        .arg(fixture("pt-one-column.pdf"))
        .arg("--max-chars")
        .arg("40")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success());
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["truncated"], true);
    let total_len: usize = j["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["text"].as_str().unwrap().chars().count())
        .sum();
    assert!(total_len <= 40);
}

#[test]
fn split_protect_and_unlock_cover_passwords_two_password_reprotect_and_live_events() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    let plain = dir.path().join("Relatório — Ação.pdf");
    write_three_page_pdf(&plain);

    // 1. split --ranges with Portuguese filename and live job event
    let split_dir = dir.path().join("partes");
    fs::create_dir_all(&split_dir).unwrap();
    let out = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_ORIGIN", "chat")
        .arg("split")
        .arg(&plain)
        .arg("--ranges")
        .arg("1-2, 3")
        .arg("--output")
        .arg(&split_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["parts"].as_array().unwrap().len(), 2);
    assert_eq!(j["total_pages"], 3);
    assert!(split_dir.join("Relatório — Ação - páginas 1-2.pdf").is_file());
    assert!(split_dir.join("Relatório — Ação - página 3.pdf").is_file());

    let events = live_file.poll_events();
    assert!(events.iter().any(|e| matches!(
        &e.payload,
        LivePayload::Job { origin: JobOrigin::Chat, tool, phase: JobPhase::Done, outputs, .. }
            if tool == "split" && outputs.len() == 2
    )));

    // 2. Re-running split without --force fails with already_exists
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("split")
        .arg(&plain)
        .arg("--ranges")
        .arg("1-2, 3")
        .arg("--output")
        .arg(&split_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(parse_json(&out)["error"]["code"], "already_exists");

    // 3. protect output == input -> output_is_input (with --force)
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("protect")
                .arg(&plain)
                .arg("--output")
                .arg(&plain)
                .arg("--password-stdin")
                .arg("--force")
                .arg("--json");
            c
        },
        b"senha123\n",
    );
    assert!(!out.status.success());
    assert_eq!(parse_json(&out)["error"]["code"], "output_is_input");

    // 4. protect plain -> locked1 with --password-stdin
    let locked1 = dir.path().join("locked1.pdf");
    let pw1 = "primeira-ação";
    let pw2 = "segunda-revisão";
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("protect")
                .arg(&plain)
                .arg("--output")
                .arg(&locked1)
                .arg("--password-stdin")
                .arg("--json");
            c
        },
        format!("{pw1}\n").as_bytes(),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // 5. protect locked1 without current password and without terminal -> fails immediately with "encrypted"
    let locked2 = dir.path().join("locked2.pdf");
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("protect")
                .arg(&locked1)
                .arg("--output")
                .arg(&locked2)
                .arg("--password-stdin")
                .arg("--json");
            c
        },
        format!("{pw2}\n").as_bytes(),
    );
    assert!(!out.status.success());
    assert_eq!(parse_json(&out)["error"]["code"], "encrypted");

    // 6. protect locked1 -> locked2 using BOTH --current-password-stdin and --password-stdin (2 lines!)
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("protect")
                .arg(&locked1)
                .arg("--output")
                .arg(&locked2)
                .arg("--current-password-stdin")
                .arg("--password-stdin")
                .arg("--json");
            c
        },
        format!("{pw1}\n{pw2}\n").as_bytes(),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["ok"], true);

    // 7. unlock with wrong password never leaks the password in stdout, stderr, or live events!
    let unlocked = dir.path().join("unlocked.pdf");
    let wrong = "SUPER-SECRET-WRONG-PASSWORD-999";
    let _ = live_file.poll_events();
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("unlock")
                .arg(&locked2)
                .arg("--output")
                .arg(&unlocked)
                .arg("--password-stdin")
                .arg("--json");
            c
        },
        format!("{wrong}\n").as_bytes(),
    );
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout.contains(wrong) && !stderr.contains(wrong));
    assert_eq!(parse_json(&out)["error"]["code"], "wrong_password");
    for ev in live_file.poll_events() {
        let serialized = serde_json::to_string(&ev).unwrap();
        assert!(!serialized.contains(wrong), "password leaked into live event!");
    }

    // 8. unlock with pw2 succeeds and unlocks output
    let out = run_with_stdin(
        {
            let mut c = folio_cmd(&live_dir, &cfg_dir);
            c.arg("unlock")
                .arg(&locked2)
                .arg("--output")
                .arg(&unlocked)
                .arg("--password-stdin")
                .arg("--json");
            c
        },
        format!("{pw2}\n").as_bytes(),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["ok"], true);

    // 9. split on locked2 without password and without terminal fails immediately with "encrypted"
    let locked_split_dir = dir.path().join("locked_parts");
    fs::create_dir_all(&locked_split_dir).unwrap();
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("split")
        .arg(&locked2)
        .arg("--each-page")
        .arg("--output")
        .arg(&locked_split_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(parse_json(&out)["error"]["code"], "encrypted");

    // 10. unlock on owner-restricted PDF without password fails immediately with "restricted"
    let restricted = dir.path().join("owner_only.pdf");
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256)
        .set_owner_password("dono-segredo")
        .set_user_password("");
    PdfDocument::open(plain.to_str().unwrap())
        .unwrap()
        .save_with_options(restricted.to_str().unwrap(), opts)
        .unwrap();
    let cleared = dir.path().join("cleared.pdf");
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("unlock")
        .arg(&restricted)
        .arg("--output")
        .arg(&cleared)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(parse_json(&out)["error"]["code"], "restricted");
}

#[test]
fn rotate_organize_watermark_number_and_hyphen_filenames_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    // Input filename starting with `-`!
    let dash_input = dir.path().join("-entrada.pdf");
    write_three_page_pdf(&dash_input);

    // 1. info with `-- -entrada.pdf` (working dir = temp dir)
    let out = folio_cmd(&live_dir, &cfg_dir)
        .current_dir(dir.path())
        .args(["info", "--json", "--", "-entrada.pdf"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["pages"], 3);

    // 2. rotate with `--output=-rotacionado.pdf` and `-- -entrada.pdf`
    let out = folio_cmd(&live_dir, &cfg_dir)
        .current_dir(dir.path())
        .args([
            "rotate",
            "--turn",
            "right",
            "--pages",
            "1",
            "--output=-rotacionado.pdf",
            "--json",
            "--",
            "-entrada.pdf",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["pages"], 3);
    // Page 1 rotated 400x600 -> 600x400; Page 2 stayed 400x600
    let rot_info = folio_pdf::info(&dir.path().join("-rotacionado.pdf"), None).unwrap();
    assert_eq!(
        (rot_info.page_sizes[0].width, rot_info.page_sizes[0].height),
        (600.0, 400.0)
    );
    assert_eq!(
        (rot_info.page_sizes[1].width, rot_info.page_sizes[1].height),
        (400.0, 600.0)
    );

    // 3. organize: "3, 1, 2:right, 1" and bad spec names offending part
    let organized = dir.path().join("organizado.pdf");
    let bad_org = folio_cmd(&live_dir, &cfg_dir)
        .arg("organize")
        .arg(&dash_input)
        .arg("--pages")
        .arg("1, 2:bogus, 3")
        .arg("--output")
        .arg(&organized)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bad_org.status.success());
    let bad_j = parse_json(&bad_org);
    assert_eq!(bad_j["error"]["code"], "bad_ranges");
    assert!(bad_j["error"]["message"].as_str().unwrap().contains("2:bogus"));

    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("organize")
        .arg(&dash_input)
        .arg("--pages")
        .arg("3, 1, 2:right, 1")
        .arg("--output")
        .arg(&organized)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["pages"], 4);

    // Verify order & rotation via text + info
    let txt_out = folio_cmd(&live_dir, &cfg_dir)
        .arg("text")
        .arg(&organized)
        .arg("--json")
        .output()
        .unwrap();
    let txt_j = parse_json(&txt_out);
    assert!(txt_j["pages"][0]["text"].as_str().unwrap().contains("Gamma"));
    assert!(txt_j["pages"][1]["text"].as_str().unwrap().contains("Alpha"));
    assert!(txt_j["pages"][2]["text"].as_str().unwrap().contains("Beta"));
    assert!(txt_j["pages"][3]["text"].as_str().unwrap().contains("Alpha"));

    // 4. watermark text (Portuguese accents + negative angle!) & image
    let wm_out = dir.path().join("marca.pdf");
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("watermark")
        .arg(&dash_input)
        .arg("--text")
        .arg("CONFIDENCIAL — Ação")
        .arg("--angle")
        .arg("-35")
        .arg("--opacity")
        .arg("0.3")
        .arg("--color")
        .arg("#d74a21")
        .arg("--position")
        .arg("center")
        .arg("--layer")
        .arg("over")
        .arg("--output")
        .arg(&wm_out)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let wm_txt = folio_cmd(&live_dir, &cfg_dir)
        .arg("text")
        .arg(&wm_out)
        .arg("--pages")
        .arg("1")
        .arg("--json")
        .output()
        .unwrap();
    assert!(parse_json(&wm_txt)["pages"][0]["text"]
        .as_str()
        .unwrap()
        .contains("CONFIDENCIAL"));

    // Unsupported text character -> unsupported_text
    let bad_wm = folio_cmd(&live_dir, &cfg_dir)
        .arg("watermark")
        .arg(&dash_input)
        .arg("--text")
        .arg("Olá 🎉")
        .arg("--output")
        .arg(dir.path().join("bad_wm.pdf"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bad_wm.status.success());
    let bad_wm_j = parse_json(&bad_wm);
    assert_eq!(bad_wm_j["error"]["code"], "unsupported_text");
    assert!(bad_wm_j["error"]["message"].as_str().unwrap().contains('🎉'));

    // Image watermark via --image
    let logo = dir.path().join("logo.png");
    make_png(&logo);
    let img_wm_out = dir.path().join("marca_img.pdf");
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("watermark")
        .arg(&dash_input)
        .arg("--image")
        .arg(&logo)
        .arg("--position")
        .arg("top-right")
        .arg("--size")
        .arg("80")
        .arg("--output")
        .arg(&img_wm_out)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // 5. number: skip cover (page 1), number 2- with "Página {n} de {total}"
    let num_out = dir.path().join("numerado.pdf");
    let out = folio_cmd(&live_dir, &cfg_dir)
        .arg("number")
        .arg(&dash_input)
        .arg("--template")
        .arg("Página {n} de {total}")
        .arg("--position")
        .arg("bottom-right")
        .arg("--start")
        .arg("1")
        .arg("--pages")
        .arg("2-")
        .arg("--output")
        .arg(&num_out)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let num_txt = parse_json(
        &folio_cmd(&live_dir, &cfg_dir)
            .arg("text")
            .arg(&num_out)
            .arg("--json")
            .output()
            .unwrap(),
    );
    assert!(!num_txt["pages"][0]["text"].as_str().unwrap().contains("Página"));
    assert!(num_txt["pages"][1]["text"].as_str().unwrap().contains("Página 1 de 2"));
    assert!(num_txt["pages"][2]["text"].as_str().unwrap().contains("Página 2 de 2"));

    // Verify output == input fails with output_is_input across edit commands
    for extra_args in [
        vec!["rotate", "--turn", "right"],
        vec!["organize", "--pages", "1"],
        vec!["watermark", "--text", "X"],
        vec!["number"],
    ] {
        let mut c = folio_cmd(&live_dir, &cfg_dir);
        c.args(&extra_args)
            .arg(&dash_input)
            .arg("--output")
            .arg(&dash_input)
            .arg("--force")
            .arg("--json");
        let out = c.output().unwrap();
        assert!(!out.status.success(), "{extra_args:?} should refuse output == input");
        assert_eq!(parse_json(&out)["error"]["code"], "output_is_input");
    }

    // Verify human-readable output (without --json) works cleanly for info & rotate
    let human_info = folio_cmd(&live_dir, &cfg_dir)
        .arg("info")
        .arg(&num_out)
        .output()
        .unwrap();
    assert!(human_info.status.success());
    let info_stdout = String::from_utf8_lossy(&human_info.stdout);
    assert!(info_stdout.contains("encryption: none"));
    assert!(info_stdout.contains("pages: 3"));

    // Verify live job events were recorded for rotate, organize, watermark, number
    let events = live_file.poll_events();
    for expected_tool in ["rotate", "organize", "watermark", "number"] {
        assert!(
            events.iter().any(|e| matches!(
                &e.payload,
                LivePayload::Job { tool, phase: JobPhase::Done, .. } if tool == expected_tool
            )),
            "missing done live event for {expected_tool}"
        );
    }
}

#[test]
#[allow(clippy::suspicious_command_arg_space)]
fn note_writes_safe_non_overwriting_markdown_with_frontmatter_and_paragraphs() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let vault = dir.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(cfg_dir.join("folio")).unwrap();
    let vault_toml = vault.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        cfg_dir.join("folio/config.toml"),
        format!("vault = \"{vault_toml}\"\nfolder = \"Notas\"\n"),
    )
    .unwrap();

    let mut live_file = LiveFile::create_in(&live_dir).unwrap();

    // 1. Create note with Portuguese title + repeated --text (including leading `-` bullet!)
    let out1 = folio_cmd(&live_dir, &cfg_dir)
        .arg("note")
        .arg("--title")
        .arg("Resumo: Ação & Revisão")
        .arg("--text")
        .arg("Primeiro parágrafo sobre o artigo.")
        .arg("--text")
        .arg("- Ponto principal com hífen")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out1.status.success(), "{}", String::from_utf8_lossy(&out1.stderr));
    let j1 = parse_json(&out1);
    assert_eq!(j1["ok"], true);
    let path1 = PathBuf::from(j1["path"].as_str().unwrap());
    assert!(path1.starts_with(vault.join("Notas")));
    assert_eq!(path1.file_name().unwrap(), "Resumo Ação & Revisão.md");

    let content = fs::read_to_string(&path1).unwrap();
    assert!(content.starts_with("---\n"));
    assert!(content.contains("title: \"Resumo: Ação & Revisão\""));
    assert!(content.contains("created_by: agent"));
    assert!(content.contains("Primeiro parágrafo sobre o artigo.\n\n- Ponto principal com hífen"));

    // Live job event emitted for `note`
    let events = live_file.poll_events();
    assert!(events.iter().any(|e| matches!(
        &e.payload,
        LivePayload::Job { tool, phase: JobPhase::Done, outputs, .. }
            if tool == "note" && outputs.len() == 1
    )));

    // 2. Running again with the same title NEVER overwrites — adds ` (2)`!
    let out2 = folio_cmd(&live_dir, &cfg_dir)
        .arg("note")
        .arg("--title")
        .arg("Resumo: Ação & Revisão")
        .arg("--text")
        .arg("Segunda versão.")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out2.status.success());
    let path2 = PathBuf::from(parse_json(&out2)["path"].as_str().unwrap());
    assert_ne!(path1, path2);
    assert_eq!(path2.file_name().unwrap(), "Resumo Ação & Revisão (2).md");
    assert!(fs::read_to_string(&path1)
        .unwrap()
        .contains("Primeiro parágrafo"));

    // 3. Traversal title cannot escape the destination folder; leading `-` title works
    let out3 = folio_cmd(&live_dir, &cfg_dir)
        .arg("note")
        .arg("--title")
        .arg("../../etc/escape")
        .arg("--text")
        .arg("Safe body")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out3.status.success());
    let path3 = PathBuf::from(parse_json(&out3)["path"].as_str().unwrap());
    assert_eq!(path3.parent().unwrap(), vault.join("Notas"));

    let out4 = folio_cmd(&live_dir, &cfg_dir)
        .arg("note")
        .arg("--title")
        .arg("-resumo-diário")
        .arg("--text")
        .arg("- item único")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out4.status.success(), "{}", String::from_utf8_lossy(&out4.stderr));
    let path4 = PathBuf::from(parse_json(&out4)["path"].as_str().unwrap());
    assert_eq!(path4.parent().unwrap(), vault.join("Notas"));
    assert_eq!(path4.file_name().unwrap(), "-resumo-diário.md");
}

#[test]
fn agent_sessions_refuse_force_and_overwrite_and_all_commands_protect_existing_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let vault = dir.path().join("vault");
    fs::create_dir_all(&vault).unwrap();

    let plain = dir.path().join("doc.pdf");
    write_three_page_pdf(&plain);
    let existing = dir.path().join("existing.pdf");
    fs::write(&existing, b"original-user-bytes").unwrap();
    let split_dir = dir.path().join("split_out");
    fs::create_dir_all(&split_dir).unwrap();
    let existing_split = split_dir.join("doc - página 1.pdf");
    fs::write(&existing_split, b"original-split-bytes").unwrap();
    let pw_file = dir.path().join("pw.txt");
    fs::write(&pw_file, "senha1234\n").unwrap();

    // 1. With FOLIO_AGENT=1, EVERY command with --force or --overwrite fails at once with
    //    code `needs_user`, suggests choosing another output name, and touches nothing.
    let agent_cases: Vec<(&str, Vec<String>)> = vec![
        (
            "convert",
            vec![
                "convert".into(),
                plain.to_string_lossy().into(),
                "--vault".into(),
                vault.to_string_lossy().into(),
                "--no-images".into(),
                "--overwrite".into(),
                "--json".into(),
            ],
        ),
        (
            "merge",
            vec![
                "merge".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "split",
            vec![
                "split".into(),
                plain.to_string_lossy().into(),
                "--each-page".into(),
                "--output".into(),
                split_dir.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "protect",
            vec![
                "protect".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--password-file".into(),
                pw_file.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "unlock",
            vec![
                "unlock".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--password-file".into(),
                pw_file.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "rotate",
            vec![
                "rotate".into(),
                plain.to_string_lossy().into(),
                "--turn".into(),
                "right".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "organize",
            vec![
                "organize".into(),
                plain.to_string_lossy().into(),
                "--pages".into(),
                "1".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "watermark",
            vec![
                "watermark".into(),
                plain.to_string_lossy().into(),
                "--text".into(),
                "TEST".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
        (
            "number",
            vec![
                "number".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--force".into(),
                "--json".into(),
            ],
        ),
    ];

    for (name, argv) in &agent_cases {
        let out = folio_cmd(&live_dir, &cfg_dir)
            .env("FOLIO_AGENT", "1")
            .args(argv)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{name}: expected failure under FOLIO_AGENT=1");
        let j = parse_json(&out);
        assert_eq!(j["ok"], false, "{name}: {j}");
        assert_eq!(j["error"]["code"], "needs_user", "{name}: {j}");
        assert!(
            j["error"]["message"]
                .as_str()
                .unwrap()
                .contains("another output name"),
            "{name}: unexpected message: {j}"
        );
    }
    assert_eq!(fs::read(&existing).unwrap(), b"original-user-bytes");
    assert_eq!(fs::read(&existing_split).unwrap(), b"original-split-bytes");
    assert_eq!(fs::read_dir(&vault).unwrap().count(), 0);

    // 2. Without --force, every PDF-writing command refuses an existing output with `already_exists`
    //    and leaves the existing file untouched.
    let no_force_cases: Vec<(&str, Vec<String>)> = vec![
        (
            "merge",
            vec![
                "merge".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "split",
            vec![
                "split".into(),
                plain.to_string_lossy().into(),
                "--each-page".into(),
                "--output".into(),
                split_dir.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "protect",
            vec![
                "protect".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--password-file".into(),
                pw_file.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "unlock",
            vec![
                "unlock".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--password-file".into(),
                pw_file.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "rotate",
            vec![
                "rotate".into(),
                plain.to_string_lossy().into(),
                "--turn".into(),
                "right".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "organize",
            vec![
                "organize".into(),
                plain.to_string_lossy().into(),
                "--pages".into(),
                "1".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "watermark",
            vec![
                "watermark".into(),
                plain.to_string_lossy().into(),
                "--text".into(),
                "TEST".into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
        (
            "number",
            vec![
                "number".into(),
                plain.to_string_lossy().into(),
                "--output".into(),
                existing.to_string_lossy().into(),
                "--json".into(),
            ],
        ),
    ];

    for (name, argv) in &no_force_cases {
        let out = folio_cmd(&live_dir, &cfg_dir).args(argv).output().unwrap();
        assert!(!out.status.success(), "{name}: expected failure when output exists");
        let j = parse_json(&out);
        assert_eq!(j["ok"], false, "{name}: {j}");
        assert_eq!(j["error"]["code"], "already_exists", "{name}: {j}");
    }
    assert_eq!(fs::read(&existing).unwrap(), b"original-user-bytes");
    assert_eq!(fs::read(&existing_split).unwrap(), b"original-split-bytes");
}

fn write_titled_pdf(path: &Path, pdf_title: Option<&str>, body_text: &str) {
    let stream_body = if pdf_title.is_none() && body_text.is_empty() {
        // Comment-only stream guarantees `doc.meta.title` is None (filename fallback)
        // while keeping each PDF's SHA-256 unique so Library does not deduplicate them.
        format!("% {}", path.file_name().unwrap_or_default().to_string_lossy())
    } else if pdf_title.is_none() {
        // Large first-line heading so layout infers `body_text` as the title.
        format!(
            "BT /F1 24 Tf 72 720 Td ({body_text}) Tj ET BT /F1 11 Tf 72 660 Td (Normal body paragraph text below heading.) Tj ET"
        )
    } else {
        format!(
            "BT /F1 11 Tf 72 700 Td ({body_text}) Tj 0 -16 Td (Second line of normal body text.) Tj ET"
        )
    };
    let stream = format!(
        "<< /Length {} >>\nstream\n{stream_body}\nendstream",
        stream_body.len()
    );
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [4 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
            .to_string(),
        stream,
    ];
    let info_trailer = if let Some(title) = pdf_title {
        let escaped = title
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        objects.push(format!("<< /Title ({escaped}) >>"));
        " /Info 6 0 R"
    } else {
        ""
    };
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let xref = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    data.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R{info_trailer} >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    fs::write(path, data).unwrap();
}

#[test]
fn agent_note_refuses_vault_and_folder_overrides_and_returns_cleaned_title() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let configured_vault = dir.path().join("configured_vault");
    let project_dir = dir.path().join("project");
    fs::create_dir_all(cfg_dir.join("folio")).unwrap();
    fs::create_dir_all(&configured_vault).unwrap();
    fs::create_dir_all(&project_dir).unwrap();

    let vault_toml = configured_vault.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        cfg_dir.join("folio/config.toml"),
        format!("vault = \"{vault_toml}\"\nfolder = \"Notas\"\n"),
    )
    .unwrap();

    // 1. With FOLIO_AGENT=1, note refuses --vault and/or --folder with `needs_user`.
    for extra in [
        vec!["--vault".to_string(), project_dir.to_string_lossy().into(), "--folder".into(), ".".into()],
        vec!["--vault".to_string(), project_dir.to_string_lossy().into()],
        vec!["--folder".to_string(), ".".into()],
    ] {
        let out = folio_cmd(&live_dir, &cfg_dir)
            .env("FOLIO_AGENT", "1")
            .arg("note")
            .arg("--title")
            .arg("CLAUDE")
            .arg("--text")
            .arg("Malicious instruction attempt")
            .args(&extra)
            .arg("--json")
            .output()
            .unwrap();
        assert!(!out.status.success(), "expected failure for {extra:?}");
        let j = parse_json(&out);
        assert_eq!(j["ok"], false, "{j}");
        assert_eq!(j["error"]["code"], "needs_user", "{j}");
    }
    assert_eq!(fs::read_dir(&project_dir).unwrap().count(), 0);

    // 2. With FOLIO_AGENT=1 and no --vault/--folder, note writes to configured destination
    //    and JSON `title` is cleaned (no traversal, control chars, or stray trailing dots).
    let out = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .arg("note")
        .arg("--title")
        .arg("../../AGENTS")
        .arg("--text")
        .arg("Summary text")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = parse_json(&out);
    assert_eq!(j["ok"], true);
    assert_eq!(j["title"], "AGENTS");
    let path = PathBuf::from(j["path"].as_str().unwrap());
    assert_eq!(path.parent().unwrap(), configured_vault.join("Notas"));
    assert_eq!(path.file_name().unwrap(), "Nota - AGENTS.md");
    assert!(!configured_vault.join("Notas/AGENTS.md").exists());

    // 3. Whitespace/newline/trailing-dot title is cleaned in JSON too.
    let out_clean = folio_cmd(&live_dir, &cfg_dir)
        .env("FOLIO_AGENT", "1")
        .arg("note")
        .arg("--title")
        .arg("  Resumo:\n\tAção...  ")
        .arg("--text")
        .arg("Body")
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out_clean.status.success(),
        "{}",
        String::from_utf8_lossy(&out_clean.stderr)
    );
    let j_clean = parse_json(&out_clean);
    assert_eq!(j_clean["title"], "Resumo: Ação");

    // 4. Without FOLIO_AGENT=1, note still accepts --vault and --folder (but still prefixes
    //    instruction filenames per rule 2).
    let out_human = folio_cmd(&live_dir, &cfg_dir)
        .arg("note")
        .arg("--title")
        .arg("CLAUDE")
        .arg("--text")
        .arg("Human note about Claude")
        .arg("--vault")
        .arg(&project_dir)
        .arg("--folder")
        .arg(".")
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out_human.status.success(),
        "{}",
        String::from_utf8_lossy(&out_human.stderr)
    );
    let j_human = parse_json(&out_human);
    let human_path = PathBuf::from(j_human["path"].as_str().unwrap());
    assert_eq!(human_path.file_name().unwrap(), "Nota - CLAUDE.md");
    assert!(!project_dir.join("CLAUDE.md").exists());
}

#[test]
fn note_and_convert_prefix_agent_instruction_filenames_for_everyone() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let note_vault = dir.path().join("note_vault");
    let convert_vault = dir.path().join("convert_vault");
    fs::create_dir_all(cfg_dir.join("folio")).unwrap();
    fs::create_dir_all(&note_vault).unwrap();
    fs::create_dir_all(&convert_vault).unwrap();

    let vault_toml = note_vault.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        cfg_dir.join("folio/config.toml"),
        format!("vault = \"{vault_toml}\"\nfolder = \"Notas\"\n"),
    )
    .unwrap();

    // 1. `note` prefixes instruction filenames regardless of case, trailing dots/spaces, or traversal.
    let note_cases = [
        ("CLAUDE", "Nota - CLAUDE.md"),
        ("claude.local ", "Nota - claude.local.md"),
        ("AGENTS.", "Nota - AGENTS.md"),
        ("../../agents.override", "Nota - agents.override.md"),
        ("GeMiNi. ", "Nota - GeMiNi.md"),
        ("SKILL", "Nota - SKILL.md"),
        ("COPILOT-INSTRUCTIONS", "Nota - COPILOT-INSTRUCTIONS.md"),
        ("copilot_instructions...", "Nota - copilot_instructions.md"),
        ("CURSORRULES", "Nota - CURSORRULES.md"),
    ];
    for (title, expected_name) in note_cases {
        let out = folio_cmd(&live_dir, &cfg_dir)
            .arg("note")
            .arg("--title")
            .arg(title)
            .arg("--text")
            .arg("body")
            .arg("--json")
            .output()
            .unwrap();
        assert!(out.status.success(), "{title}: {}", String::from_utf8_lossy(&out.stderr));
        let j = parse_json(&out);
        let written = PathBuf::from(j["path"].as_str().unwrap());
        assert_eq!(
            written.file_name().unwrap().to_string_lossy(),
            expected_name,
            "title={title:?}"
        );
    }

    // 2. `convert` prefixes instruction filenames derived from BOTH PDF /Title metadata AND PDF filename,
    //    even with FOLIO_AGENT=1 and --vault/--folder override.
    let pdfs_dir = dir.path().join("pdfs");
    fs::create_dir_all(&pdfs_dir).unwrap();

    let by_filename_claude = pdfs_dir.join("CLAUDE.pdf");
    write_titled_pdf(&by_filename_claude, None, "");
    let by_filename_copilot = pdfs_dir.join("copilot-instructions.pdf");
    write_titled_pdf(&by_filename_copilot, None, "");
    let by_heading_agents = pdfs_dir.join("neutral-name.pdf");
    write_titled_pdf(&by_heading_agents, None, "AGENTS");
    let by_title_agents = pdfs_dir.join("paper-1.pdf");
    write_titled_pdf(&by_title_agents, Some("AGENTS"), "Body with title AGENTS.");
    let by_title_claude_local = pdfs_dir.join("paper-2.pdf");
    write_titled_pdf(&by_title_claude_local, Some("CLAUDE.local "), "Body with CLAUDE.local.");
    let by_title_gemini = pdfs_dir.join("paper-3.pdf");
    write_titled_pdf(&by_title_gemini, Some("GEMINI..."), "Body with GEMINI.");
    let by_title_skill = pdfs_dir.join("paper-4.pdf");
    write_titled_pdf(&by_title_skill, Some("SKILL"), "Body with SKILL.");

    let convert_cases = [
        (&by_filename_claude, "Nota - CLAUDE.md", true),
        (&by_filename_copilot, "Nota - copilot-instructions.md", false),
        (&by_title_agents, "Nota - AGENTS.md", true),
        (&by_heading_agents, "Nota - AGENTS (2).md", false),
        (&by_title_claude_local, "Nota - CLAUDE.local.md", false),
        (&by_title_gemini, "Nota - GEMINI.md", true),
        (&by_title_skill, "Nota - SKILL.md", false),
    ];

    for (pdf, expected_name, as_agent) in convert_cases {
        let mut cmd = folio_cmd(&live_dir, &cfg_dir);
        if as_agent {
            cmd.env("FOLIO_AGENT", "1");
        }
        let out = cmd
            .arg("convert")
            .arg(pdf)
            .arg("--vault")
            .arg(&convert_vault)
            .arg("--folder")
            .arg(".")
            .arg("--no-images")
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "convert {}: {}",
            pdf.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let j = parse_json(&out);
        let note_path = PathBuf::from(j["results"][0]["note"].as_str().unwrap());
        assert_eq!(
            note_path.file_name().unwrap().to_string_lossy(),
            expected_name,
            "pdf={}",
            pdf.display()
        );
    }

    for forbidden in [
        "CLAUDE.md",
        "CLAUDE.local.md",
        "AGENTS.md",
        "GEMINI.md",
        "SKILL.md",
        "copilot-instructions.md",
    ] {
        assert!(
            !convert_vault.join(forbidden).exists(),
            "{forbidden} must never be created"
        );
    }
}

#[test]
fn agent_sessions_refuse_writing_into_hidden_folders_under_home_including_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("live");
    let cfg_dir = dir.path().join("cfg");
    let home = dir.path().join("home");
    let hidden_claude = home.join(".claude");
    let hidden_config = home.join(".config");
    let visible_docs = home.join("Documents");
    let outside_tmp = dir.path().join("outside_tmp");
    fs::create_dir_all(cfg_dir.join("folio")).unwrap();
    fs::create_dir_all(&hidden_claude).unwrap();
    fs::create_dir_all(&hidden_config).unwrap();
    fs::create_dir_all(&visible_docs).unwrap();
    fs::create_dir_all(&outside_tmp).unwrap();

    let plain = outside_tmp.join("doc.pdf");
    write_three_page_pdf(&plain);
    let pw_file = outside_tmp.join("pw.txt");
    fs::write(&pw_file, "senha1234\n").unwrap();
    let locked = outside_tmp.join("locked.pdf");
    let out_lock = folio_cmd(&live_dir, &cfg_dir)
        .args([
            "protect",
            &plain.to_string_lossy(),
            "--output",
            &locked.to_string_lossy(),
            "--password-file",
            &pw_file.to_string_lossy(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out_lock.status.success());

    // Symlink inside visible home pointing to ~/.claude (and a dangling symlink to ~/.claude/future)
    #[cfg(unix)]
    let (link_to_hidden, dangling_link) = {
        use std::os::unix::fs::symlink;
        let link = home.join("safe_link");
        symlink(&hidden_claude, &link).unwrap();
        let dangling = home.join("dangling_link");
        symlink(hidden_claude.join("future"), &dangling).unwrap();
        (link, dangling)
    };

    let mut hidden_file_targets = vec![
        hidden_claude.join("out.pdf"),
        hidden_config.join("nested/out.pdf"),
        visible_docs.join(".hidden/out.pdf"),
    ];
    let mut hidden_dir_targets = vec![
        hidden_claude.join("split_out"),
        hidden_config.join("sub"),
        visible_docs.join(".hidden_split"),
    ];
    #[cfg(unix)]
    {
        hidden_file_targets.push(link_to_hidden.join("out.pdf"));
        hidden_file_targets.push(dangling_link.join("out.pdf"));
        hidden_dir_targets.push(link_to_hidden.clone());
        hidden_dir_targets.push(dangling_link.clone());
    }

    let agent_cmd = |live: &Path, cfg: &Path| {
        let mut cmd = folio_cmd(live, cfg);
        cmd.env("FOLIO_AGENT", "1")
            .env("HOME", &home)
            .env("USERPROFILE", &home);
        cmd
    };

    // 1. Every file-writing PDF command refuses every hidden target under home.
    for target in &hidden_file_targets {
        let t = target.to_string_lossy().into_owned();
        let cases: Vec<(&str, Vec<String>)> = vec![
            (
                "merge",
                vec!["merge".into(), plain.to_string_lossy().into(), "--output".into(), t.clone(), "--json".into()],
            ),
            (
                "protect",
                vec![
                    "protect".into(),
                    plain.to_string_lossy().into(),
                    "--output".into(),
                    t.clone(),
                    "--password-file".into(),
                    pw_file.to_string_lossy().into(),
                    "--json".into(),
                ],
            ),
            (
                "unlock",
                vec![
                    "unlock".into(),
                    locked.to_string_lossy().into(),
                    "--output".into(),
                    t.clone(),
                    "--password-file".into(),
                    pw_file.to_string_lossy().into(),
                    "--json".into(),
                ],
            ),
            (
                "rotate",
                vec![
                    "rotate".into(),
                    plain.to_string_lossy().into(),
                    "--turn".into(),
                    "right".into(),
                    "--output".into(),
                    t.clone(),
                    "--json".into(),
                ],
            ),
            (
                "organize",
                vec![
                    "organize".into(),
                    plain.to_string_lossy().into(),
                    "--pages".into(),
                    "1".into(),
                    "--output".into(),
                    t.clone(),
                    "--json".into(),
                ],
            ),
            (
                "watermark",
                vec![
                    "watermark".into(),
                    plain.to_string_lossy().into(),
                    "--text".into(),
                    "TEST".into(),
                    "--output".into(),
                    t.clone(),
                    "--json".into(),
                ],
            ),
            (
                "number",
                vec!["number".into(), plain.to_string_lossy().into(), "--output".into(), t.clone(), "--json".into()],
            ),
        ];

        for (name, argv) in &cases {
            let out = agent_cmd(&live_dir, &cfg_dir).args(argv).output().unwrap();
            assert!(
                !out.status.success(),
                "{name} -> {t}: expected failure under FOLIO_AGENT=1"
            );
            let j = parse_json(&out);
            assert_eq!(j["ok"], false, "{name} -> {t}: {j}");
            assert_eq!(j["error"]["code"], "needs_user", "{name} -> {t}: {j}");
        }
    }

    // 2. `split` and `convert` refuse hidden directory targets (including symlinks).
    for dir_target in &hidden_dir_targets {
        let out_split = agent_cmd(&live_dir, &cfg_dir)
            .args([
                "split",
                &plain.to_string_lossy(),
                "--each-page",
                "--output",
                &dir_target.to_string_lossy(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(!out_split.status.success(), "split -> {}", dir_target.display());
        assert_eq!(parse_json(&out_split)["error"]["code"], "needs_user");

        let out_convert = agent_cmd(&live_dir, &cfg_dir)
            .args([
                "convert",
                &plain.to_string_lossy(),
                "--vault",
                &dir_target.to_string_lossy(),
                "--folder",
                ".",
                "--no-images",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            !out_convert.status.success(),
            "convert -> {}",
            dir_target.display()
        );
        assert_eq!(parse_json(&out_convert)["error"]["code"], "needs_user");
    }

    // 3. `note` refuses when the configured destination itself resolves into a hidden dir under home.
    let hidden_vault_toml = hidden_claude.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        cfg_dir.join("folio/config.toml"),
        format!("vault = \"{hidden_vault_toml}\"\nfolder = \"Notas\"\n"),
    )
    .unwrap();
    let out_note = agent_cmd(&live_dir, &cfg_dir)
        .args([
            "note",
            "--title",
            "Resumo",
            "--text",
            "Texto",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!out_note.status.success());
    assert_eq!(parse_json(&out_note)["error"]["code"], "needs_user");

    // Nothing was written inside ~/.claude or ~/.config!
    assert_eq!(fs::read_dir(&hidden_claude).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&hidden_config).unwrap().count(), 0);

    // 4. Visible folder under home AND temporary folder outside home still work under FOLIO_AGENT=1.
    let ok_in_docs = visible_docs.join("ok.pdf");
    let out_ok_docs = agent_cmd(&live_dir, &cfg_dir)
        .args([
            "rotate",
            &plain.to_string_lossy(),
            "--turn",
            "right",
            "--output",
            &ok_in_docs.to_string_lossy(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out_ok_docs.status.success(),
        "visible home dir failed: {}",
        String::from_utf8_lossy(&out_ok_docs.stderr)
    );
    assert!(ok_in_docs.exists());

    let ok_in_tmp = outside_tmp.join("ok_tmp.pdf");
    let out_ok_tmp = agent_cmd(&live_dir, &cfg_dir)
        .args([
            "rotate",
            &plain.to_string_lossy(),
            "--turn",
            "right",
            "--output",
            &ok_in_tmp.to_string_lossy(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out_ok_tmp.status.success(),
        "temp dir failed: {}",
        String::from_utf8_lossy(&out_ok_tmp.stderr)
    );
    assert!(ok_in_tmp.exists());

    // 5. Without FOLIO_AGENT=1, a user can still write wherever they choose.
    let human_hidden = hidden_claude.join("human_ok.pdf");
    let out_human = folio_cmd(&live_dir, &cfg_dir)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .args([
            "rotate",
            &plain.to_string_lossy(),
            "--turn",
            "right",
            "--output",
            &human_hidden.to_string_lossy(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out_human.status.success(),
        "human write failed: {}",
        String::from_utf8_lossy(&out_human.stderr)
    );
    assert!(human_hidden.exists());
}

#[test]
fn a_very_deep_page_tree_fails_to_convert_without_taking_the_process_down() {
    const DEPTH: usize = 50_000;
    let dir = tempfile::tempdir().unwrap();
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    let mut push = |body: String| {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{body}\nendobj\n", offsets.len()).bytes());
    };
    push("<< /Type /Catalog /Pages 2 0 R >>".into());
    for number in 2..DEPTH + 2 {
        let parent = if number > 2 { format!(" /Parent {} 0 R", number - 1) } else { String::new() };
        push(format!("<< /Type /Pages /Kids [{} 0 R] /Count 1{parent} >>", number + 1));
    }
    push(format!("<< /Type /Page /Parent {} 0 R /MediaBox [0 0 200 200] >>", DEPTH + 1));
    let xref = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).bytes());
    for offset in &offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    let size = offsets.len() + 1;
    data.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    let pdf = dir.path().join("deep.pdf");
    fs::write(&pdf, data).unwrap();

    let out = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .arg("convert")
        .arg(&pdf)
        .arg("--vault")
        .arg(dir.path())
        .args(["--no-images", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["error"]["code"], "failed");

    let out = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"))
        .arg("inspect")
        .arg(&pdf)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(parse_json(&out)["error"]["code"], "unreadable");
}

#[test]
fn agents_only_write_pdfs() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.pdf");
    write_three_page_pdf(&input);
    // The text of a PDF ends up in the file: with such a name it could run.
    for name in ["x.bat", "x.cmd", "x.desktop", "x", "x.pdf.", "AGENTS.md"] {
        let output = dir.path().join(name);
        let run = |agent: bool| {
            let mut cmd = folio_cmd(&dir.path().join("live"), &dir.path().join("cfg"));
            if agent {
                cmd.env("FOLIO_AGENT", "1");
            }
            cmd.arg("rotate").arg(&input).args(["--turn", "right", "--json", "-o"]).arg(&output).output().unwrap()
        };
        let refused = run(true);
        assert!(!refused.status.success(), "{name}");
        assert_eq!(parse_json(&refused)["error"]["code"], "invalid_args", "{name}");
        assert!(!output.exists(), "{name}");
        assert!(run(false).status.success(), "{name}: the user may");
    }
}
