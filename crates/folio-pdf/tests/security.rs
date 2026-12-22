//! Integration tests for [`folio_pdf::protect`] and [`folio_pdf::unlock`].

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use folio_pdf::{
    info, inspect, inspect_with, protect, unlock, EncryptionState, PdfProblem, ToolError,
};
use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
use tempfile::TempDir;

fn write_sample_pdf(path: &Path, words: &str) {
    let stream = format!("BT /F1 12 Tf 72 700 Td ({words}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R \
         /Resources << /Font << /F1 4 0 R >> >> >>"
            .to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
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
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1)
            .bytes(),
    );
    fs::write(path, data).unwrap();
}

fn page_text(doc: &PdfDocument, index: i32) -> String {
    let page = doc.load_pdf_page(index).unwrap();
    page.to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
}

fn assert_no_tmp_files(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(!name.ends_with(".tmp"), "temporary file left behind: {name}");
    }
}

struct Case {
    dir: TempDir,
}

impl Case {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

#[test]
fn protect_and_unlock_roundtrip_with_aes256_and_external_verification() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    write_sample_pdf(&plain, "Confidential Folio Page");
    let never = AtomicBool::new(false);

    // Non-ASCII UTF-8 password (Portuguese accents + emoji)
    let password = "ação-segura-🔐-2026";
    let locked = case.path("locked.pdf");
    let report = protect(&plain, None, password, &locked, false, &never).unwrap();
    assert_eq!(report.output, locked);
    assert_eq!(report.pages, 1);
    assert_eq!(report.bytes, fs::metadata(&locked).unwrap().len());
    assert!(!report.signed_input);
    assert_no_tmp_files(case.dir.path());

    // Verify in MuPDF: requires password, rejects wrong password, opens with password
    assert_eq!(inspect(&locked).problem, Some(PdfProblem::Encrypted));
    assert_eq!(inspect_with(&locked, Some("wrong-pw")).problem, Some(PdfProblem::WrongPassword));
    assert_eq!(inspect_with(&locked, Some(password)).pages, Some(1));

    let mut doc = PdfDocument::open(locked.to_str().unwrap()).unwrap();
    assert!(doc.needs_password().unwrap());
    assert!(!doc.authenticate("").unwrap());
    assert!(doc.authenticate(password).unwrap());
    assert!(page_text(&doc, 0).contains("Confidential Folio Page"));
    // Verify AES-256 (V=5, R=6) in /Encrypt dictionary
    let encrypt = doc.trailer().unwrap().get_dict("Encrypt").unwrap().unwrap();
    assert_eq!(encrypt.get_dict("V").unwrap().unwrap().as_int().unwrap(), 5);
    assert_eq!(encrypt.get_dict("R").unwrap().unwrap().as_int().unwrap(), 6);
    drop(doc);

    // Verify externally with qpdf when installed (checks AES-256 and password)
    if let Ok(status_no_pw) = Command::new("qpdf").arg("--check").arg(&locked).output() {
        assert!(!status_no_pw.status.success(), "qpdf should fail without password");
        let with_pw = Command::new("qpdf")
            .arg(format!("--password={password}"))
            .arg("--show-encryption")
            .arg(&locked)
            .output()
            .unwrap();
        assert!(
            with_pw.status.success(),
            "qpdf failed with password: {}",
            String::from_utf8_lossy(&with_pw.stderr)
        );
        let stdout = String::from_utf8_lossy(&with_pw.stdout);
        assert!(stdout.contains("R = 6"), "expected R = 6 in qpdf output:\n{stdout}");
        assert!(
            stdout.contains("AESv3") || stdout.contains("256-bit AES"),
            "expected AES-256 (AESv3) in qpdf output:\n{stdout}"
        );
        assert!(
            stdout.contains("Supplied password is owner password")
                && stdout.contains("Supplied password is user password"),
            "expected same user and owner password in qpdf output:\n{stdout}"
        );
    }

    // Unlock back to plain PDF
    let unlocked = case.path("unlocked.pdf");
    let unlock_report = unlock(&locked, Some(password), &unlocked, false, &never).unwrap();
    assert_eq!(unlock_report.pages, 1);
    assert_eq!(unlock_report.bytes, fs::metadata(&unlocked).unwrap().len());
    assert!(!unlock_report.signed_input);
    assert_eq!(inspect(&unlocked).pages, Some(1));
    assert_eq!(inspect(&unlocked).problem, None);
    let plain_doc = PdfDocument::open(unlocked.to_str().unwrap()).unwrap();
    assert!(!plain_doc.needs_password().unwrap());
    assert!(plain_doc.trailer().unwrap().get_dict("Encrypt").unwrap().is_none());
    assert!(page_text(&plain_doc, 0).contains("Confidential Folio Page"));
    assert_no_tmp_files(case.dir.path());
}

#[test]
fn reprotects_already_protected_pdf_and_unlocks_owner_restricted_pdf() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    write_sample_pdf(&plain, "Reprotect Test");
    let never = AtomicBool::new(false);

    let first_pw = "primeira-senha";
    let second_pw = "segunda-senha-ç";
    let locked1 = case.path("locked1.pdf");
    let locked2 = case.path("locked2.pdf");
    protect(&plain, None, first_pw, &locked1, false, &never).unwrap();

    // Without current password -> AlreadyProtected
    let err = protect(&locked1, None, second_pw, &locked2, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::AlreadyProtected(ref p) if p == &locked1));
    assert!(!locked2.exists());

    // With wrong current password -> WrongPassword and password never leaked
    let wrong = "errada-muito-secreta-999";
    let err = protect(&locked1, Some(wrong), second_pw, &locked2, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(ref p) if p == &locked1));
    assert!(!err.to_string().contains(wrong));
    assert!(!err.to_string().contains(second_pw));
    assert!(!format!("{err:?}").contains(wrong));
    assert!(!format!("{err:?}").contains(second_pw));
    assert!(!locked2.exists());

    // With right current password -> re-encrypts with second_pw
    protect(&locked1, Some(first_pw), second_pw, &locked2, false, &never).unwrap();
    assert_eq!(inspect_with(&locked2, Some(first_pw)).problem, Some(PdfProblem::WrongPassword));
    assert_eq!(inspect_with(&locked2, Some(second_pw)).pages, Some(1));

    // Owner-restricted PDF (empty user password):
    // - unlock with None returns ToolError::Restricted
    // - unlock with Some("") or wrong password returns ToolError::WrongPassword
    // - unlock with the owner password succeeds and removes /Encrypt
    let restricted = case.path("restricted.pdf");
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256).set_owner_password("owner-secret").set_user_password("");
    PdfDocument::open(plain.to_str().unwrap())
        .unwrap()
        .save_with_options(restricted.to_str().unwrap(), opts)
        .unwrap();
    let cleared = case.path("cleared.pdf");
    let err = unlock(&restricted, None, &cleared, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::Restricted(ref p) if p == &restricted), "got {err:?}");
    assert!(!cleared.exists());

    let err = unlock(&restricted, Some(""), &cleared, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(ref p) if p == &restricted), "got {err:?}");
    assert!(!cleared.exists());

    let wrong_owner = "not-the-owner-999";
    let err = unlock(&restricted, Some(wrong_owner), &cleared, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(ref p) if p == &restricted), "got {err:?}");
    assert!(!err.to_string().contains(wrong_owner));
    assert!(!cleared.exists());

    let report = unlock(&restricted, Some("owner-secret"), &cleared, false, &never).unwrap();
    assert!(!report.signed_input);
    let doc = PdfDocument::open(cleared.to_str().unwrap()).unwrap();
    assert!(doc.trailer().unwrap().get_dict("Encrypt").unwrap().is_none());
    assert_no_tmp_files(case.dir.path());
}

#[test]
fn protect_and_unlock_report_signed_input() {
    let case = Case::new();
    let signed = case.path("signed.pdf");
    let stream = "BT /F1 12 Tf 72 700 Td (Signed) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /SigFlags 3 >> >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R \
         /Resources << /Font << /F1 4 0 R >> >> /Annots [6 0 R] >>"
            .to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /FT /Sig /T (sig) /V 7 0 R /Type /Annot /Subtype /Widget /Rect [0 0 9 9] >>".to_string(),
        "<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 1 2 3] /Contents <00> >>".to_string(),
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
    fs::write(&signed, data).unwrap();

    let never = AtomicBool::new(false);
    let locked = case.path("signed-locked.pdf");
    let protect_report = protect(&signed, None, "senha-1234", &locked, false, &never).unwrap();
    assert!(protect_report.signed_input);

    let unlocked = case.path("signed-unlocked.pdf");
    let unlock_report = unlock(&locked, Some("senha-1234"), &unlocked, false, &never).unwrap();
    assert!(unlock_report.signed_input);
    assert_no_tmp_files(case.dir.path());
}

#[test]
fn validates_errors_passwords_output_and_cancellation() {
    let case = Case::new();
    let plain = case.path("plain.pdf");
    write_sample_pdf(&plain, "Edge Cases");
    let out = case.path("out.pdf");
    let never = AtomicBool::new(false);

    // Weak passwords (too short, NUL byte, >127 UTF-8 bytes) — never leak the password!
    let short = "a1!";
    let err = protect(&plain, None, short, &out, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WeakPassword(_)));
    assert!(!err.to_string().contains(short));

    let with_nul = "abcd\0efgh";
    let err = protect(&plain, None, with_nul, &out, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WeakPassword(_)));
    assert!(!err.to_string().contains("abcd"));

    let too_long = "á".repeat(64); // 128 UTF-8 bytes > 127
    let err = protect(&plain, None, &too_long, &out, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WeakPassword(_)));
    assert!(!err.to_string().contains(&too_long));

    // 4-char non-ASCII password is valid (4 chars >= MIN_PASSWORD_CHARS)
    let four_chars = "ação";
    protect(&plain, None, four_chars, &out, false, &never).unwrap();
    assert_eq!(inspect_with(&out, Some(four_chars)).pages, Some(1));

    // OutputExists when replace=false
    let err = protect(&plain, None, "valid123", &out, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::OutputExists(ref p) if p == &out));

    // OutputIsInput (same path and hard link)
    let err = protect(&plain, None, "valid123", &plain, true, &never).unwrap_err();
    assert!(matches!(err, ToolError::OutputIsInput(ref p) if p == &plain));
    let hard = case.path("hard.pdf");
    fs::hard_link(&plain, &hard).unwrap();
    let err = protect(&plain, None, "valid123", &hard, true, &never).unwrap_err();
    assert!(matches!(err, ToolError::OutputIsInput(ref p) if p == &plain));

    // unlock on plain PDF -> NotEncrypted
    let unlocked = case.path("unlocked.pdf");
    let err = unlock(&plain, None, &unlocked, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::NotEncrypted(ref p) if p == &plain));
    assert!(!unlocked.exists());

    // unlock on locked PDF without password -> Encrypted; wrong password -> WrongPassword (no leak)
    let err = unlock(&out, None, &unlocked, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::Encrypted(ref p) if p == &out));
    let wrong = "not-the-right-pw-42";
    let err = unlock(&out, Some(wrong), &unlocked, false, &never).unwrap_err();
    assert!(matches!(err, ToolError::WrongPassword(ref p) if p == &out));
    assert!(!err.to_string().contains(wrong));
    assert!(!format!("{err:?}").contains(wrong));
    assert!(!unlocked.exists());

    // Cancel before starting leaves no files behind
    let cancelled = AtomicBool::new(true);
    let cancel_out = case.path("cancel.pdf");
    assert!(matches!(
        protect(&plain, None, "valid123", &cancel_out, false, &cancelled),
        Err(ToolError::Cancelled)
    ));
    assert!(matches!(
        unlock(&out, Some(four_chars), &cancel_out, false, &cancelled),
        Err(ToolError::Cancelled)
    ));
    assert!(!cancel_out.exists());
    assert_no_tmp_files(case.dir.path());
}

#[test]
fn info_reports_restricted_with_owner_password_and_hides_encrypted_metadata() {
    let case = Case::new();
    let plain = case.path("titled.pdf");
    // Include /Info dictionary with Title and Author
    let stream = "BT /F1 12 Tf 72 700 Td (Meta Test) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R \
         /Resources << /Font << /F1 4 0 R >> >> >>"
            .to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Title (Secret Title) /Author (Secret Author) >>".to_string(),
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
            "trailer\n<< /Size {} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    fs::write(&plain, data).unwrap();

    let never = AtomicBool::new(false);
    let locked = case.path("locked_meta.pdf");
    protect(&plain, None, "senha-meta", &locked, false, &never).unwrap();

    // Locked without password: encryption == Locked, title/author/signed MUST be None (never encrypted garbage).
    let locked_no_pw = info(&locked, None).unwrap();
    assert_eq!(locked_no_pw.encryption, EncryptionState::Locked);
    assert_eq!(locked_no_pw.title, None);
    assert_eq!(locked_no_pw.author, None);
    assert_eq!(locked_no_pw.signed, None);

    // Locked with correct password: reads metadata and pages, encryption stays Locked.
    let locked_with_pw = info(&locked, Some("senha-meta")).unwrap();
    assert_eq!(locked_with_pw.encryption, EncryptionState::Locked);
    assert_eq!(locked_with_pw.title.as_deref(), Some("Secret Title"));
    assert_eq!(locked_with_pw.author.as_deref(), Some("Secret Author"));
    assert_eq!(locked_with_pw.pages, Some(1));
    assert_eq!(locked_with_pw.signed, Some(false));

    // Owner-restricted PDF (empty user password): Restricted both with None AND with the owner password.
    let restricted = case.path("restricted_meta.pdf");
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256)
        .set_owner_password("owner-meta")
        .set_user_password("");
    PdfDocument::open(plain.to_str().unwrap())
        .unwrap()
        .save_with_options(restricted.to_str().unwrap(), opts)
        .unwrap();

    let rest_no_pw = info(&restricted, None).unwrap();
    assert_eq!(rest_no_pw.encryption, EncryptionState::Restricted);
    assert_eq!(rest_no_pw.pages, Some(1));

    let rest_with_owner = info(&restricted, Some("owner-meta")).unwrap();
    assert_eq!(rest_with_owner.encryption, EncryptionState::Restricted);
    assert_eq!(rest_with_owner.title.as_deref(), Some("Secret Title"));
    assert_eq!(rest_with_owner.pages, Some(1));

    assert!(matches!(
        info(&restricted, Some("wrong-owner")),
        Err(ToolError::WrongPassword(_))
    ));
}

#[test]
fn empty_streams_outside_pages_stay_whole_when_protected() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("form.pdf");
    let output = dir.path().join("locked.pdf");
    // An unchecked box usually looks like this: an empty drawing.
    let mut doc = PdfDocument::new();
    doc.new_page((200.0, 200.0)).unwrap();
    let mut look = doc.new_dict().unwrap();
    look.dict_put("Type", mupdf::pdf::PdfObject::new_name("XObject").unwrap()).unwrap();
    let empty = mupdf::Buffer::from_bytes(b"").unwrap();
    let look = doc.add_stream(&empty, Some(&look), false).unwrap();
    doc.catalog().unwrap().dict_put("Look", look).unwrap();
    doc.save(input.to_str().unwrap()).unwrap();

    protect(&input, None, "segredo", &output, false, &AtomicBool::new(false)).unwrap();

    // The declared length of every stream leads to its `endstream`.
    let data = fs::read(&output).unwrap();
    let find = |from: usize, needle: &[u8]| {
        data[from..].windows(needle.len()).position(|w| w == needle).map(|at| from + at)
    };
    let mut at = 0;
    let mut streams = 0;
    while let Some(start) = find(at, b"stream\n") {
        let dict_start = data[..start].windows(4).rposition(|w| w == b" obj").unwrap();
        let dict = String::from_utf8_lossy(&data[dict_start..start]).into_owned();
        let length: usize = dict.split("/Length ").nth(1).unwrap()
            .chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
        let end = start + b"stream\n".len() + length;
        assert!(data[end..].starts_with(b"\nendstream") || data[end..].starts_with(b"endstream"), "{dict}");
        streams += 1;
        at = find(end, b"endstream").unwrap() + b"endstream".len();
    }
    assert!(streams >= 1);
}

#[test]
fn rebuilt_files_keep_owner_restrictions() {
    use folio_pdf::{organize, rotate, split, PageEdit, SplitPlan, Turn};
    let case = Case::new();
    let never = AtomicBool::new(false);
    let plain = case.path("plain.pdf");
    write_sample_pdf(&plain, "Restrito");
    let restricted = case.path("restrito.pdf");
    let allowed = mupdf::pdf::Permission::COPY | mupdf::pdf::Permission::ACCESSIBILITY;
    let mut opts = PdfWriteOptions::default();
    opts.set_encryption(Encryption::Aes256)
        .set_owner_password("dono-secreto")
        .set_user_password("")
        .set_permissions(allowed);
    let words = |path: &Path| {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        assert!(!doc.needs_password().unwrap(), "{path:?}");
        assert!(page_text(&doc, 0).contains("Restrito"));
        let encrypt = doc.trailer().unwrap().get_dict("Encrypt").unwrap().expect("still restricted");
        encrypt.get_dict("P").unwrap().unwrap().as_int().unwrap()
    };
    PdfDocument::open(plain.to_str().unwrap())
        .unwrap()
        .save_with_options(restricted.to_str().unwrap(), opts)
        .unwrap();
    let before = words(&restricted);

    for (name, password) in [("sem", None), ("com", Some("dono-secreto"))] {
        let out = case.path(&format!("{name}.pdf"));
        let edits = [PageEdit { source: 1, turn: Some(Turn::Right) }];
        organize(&restricted, password, &edits, &out, false, |_| {}, &never).unwrap();
        assert_eq!(words(&out), before, "{name}");

        let folder = case.path(name);
        fs::create_dir(&folder).unwrap();
        let report = split(&restricted, password, &SplitPlan::EachPage, &folder, false, |_| {}, &never).unwrap();
        for part in &report.parts {
            assert_eq!(words(&part.output), before, "{name}");
        }
        let turned = case.path(&format!("{name}-girado.pdf"));
        rotate(&restricted, password, None, Turn::Right, &turned, false, |_| {}, &never).unwrap();
        assert_eq!(words(&turned), before, "{name}");

        // Whoever knows the owner password keeps it; nobody else gets one.
        let opened = unlock(&out, Some("dono-secreto"), &case.path(&format!("{name}-livre.pdf")), false, &never);
        assert_eq!(opened.is_ok(), password.is_some(), "{name}");
        for file in [&out, &report.parts[0].output, &turned] {
            if let Ok(check) = Command::new("qpdf").arg("--check").arg(file).output() {
                let said = String::from_utf8_lossy(&check.stdout);
                assert!(said.contains("AESv3") && said.contains("print high resolution: not allowed"), "{said}");
                assert!(!String::from_utf8_lossy(&check.stderr).contains("endstream"));
            }
        }
    }
    assert_no_tmp_files(case.dir.path());
}
