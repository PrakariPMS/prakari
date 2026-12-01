use std::fmt;
use std::fmt::Write as _;

use qrcode::{Color, QrCode};

const PAGE_WIDTH_PT: f64 = 612.0;
const PAGE_HEIGHT_PT: f64 = 792.0;
const MARGIN_X: f64 = 48.0;
const QR_BOX_PT: f64 = 152.0;
const QR_QUIET_MODULES: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySheetInfo {
    pub practice_id: String,
    pub practice_name: String,
    pub created_at: String,
    pub fingerprint: String,
    pub db_snapshot_key: String,
    pub db_snapshot_recipient: String,
    pub image_repo_password: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    QrEncodeFailed(String),
}

impl fmt::Display for PdfError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PdfError::QrEncodeFailed(detail) => {
                write!(formatter, "cannot encode recovery QR code: {detail}")
            }
        }
    }
}

pub fn render_recovery_sheet_pdf(info: &RecoverySheetInfo) -> Result<Vec<u8>, PdfError> {
    let db_qr = QrCode::new(info.db_snapshot_key.as_bytes())
        .map_err(|failure| PdfError::QrEncodeFailed(failure.to_string()))?;
    let image_qr = QrCode::new(info.image_repo_password.as_bytes())
        .map_err(|failure| PdfError::QrEncodeFailed(failure.to_string()))?;

    let stream = build_page_stream(info, &db_qr, &image_qr);
    Ok(assemble_single_page_pdf(&stream))
}

fn build_page_stream(info: &RecoverySheetInfo, db_qr: &QrCode, image_qr: &QrCode) -> String {
    let mut content = String::with_capacity(32 * 1024);

    let _ = writeln!(content, "0 0 0 rg 0 0 0 RG 0.75 w");
    draw_text(
        &mut content,
        "F2",
        18.0,
        MARGIN_X,
        742.0,
        "Prakari Managed Backup Recovery Sheet",
    );
    draw_text(
        &mut content,
        "F1",
        10.0,
        MARGIN_X,
        724.0,
        "Print this single page and store it in a locked safe or off-site fireproof box.",
    );
    draw_horizontal_rule(&mut content, MARGIN_X, 714.0, PAGE_WIDTH_PT - MARGIN_X);

    draw_text(
        &mut content,
        "F2",
        11.0,
        MARGIN_X,
        694.0,
        &format!("Practice: {}", info.practice_name),
    );
    draw_text(
        &mut content,
        "F1",
        10.0,
        MARGIN_X,
        678.0,
        &format!("Practice ID: {}", info.practice_id),
    );
    draw_text(
        &mut content,
        "F1",
        10.0,
        320.0,
        678.0,
        &format!("Created (UTC): {}", info.created_at),
    );
    draw_text(
        &mut content,
        "F3",
        8.5,
        MARGIN_X,
        661.0,
        &format!("Fingerprint: {}", info.fingerprint),
    );
    draw_horizontal_rule(&mut content, MARGIN_X, 650.0, PAGE_WIDTH_PT - MARGIN_X);

    draw_text(
        &mut content,
        "F2",
        11.0,
        MARGIN_X,
        632.0,
        "1. Database Snapshot Encryption Key (age identity)",
    );
    draw_text(
        &mut content,
        "F3",
        8.5,
        MARGIN_X,
        616.0,
        &info.db_snapshot_key,
    );
    draw_text(
        &mut content,
        "F3",
        8.0,
        MARGIN_X,
        603.0,
        &format!("Recipient: {}", info.db_snapshot_recipient),
    );

    draw_text(
        &mut content,
        "F2",
        11.0,
        MARGIN_X,
        582.0,
        "2. Image Repository Password (rustic / restic)",
    );
    draw_text(
        &mut content,
        "F3",
        8.5,
        MARGIN_X,
        566.0,
        &info.image_repo_password,
    );

    let qr_bottom_y = 388.0;
    let left_qr_x = 88.0;
    let right_qr_x = 368.0;

    draw_text(
        &mut content,
        "F2",
        10.0,
        left_qr_x,
        qr_bottom_y + QR_BOX_PT + 10.0,
        "Database Snapshot Key QR (age)",
    );
    draw_qr_code(&mut content, db_qr, left_qr_x, qr_bottom_y, QR_BOX_PT);

    draw_text(
        &mut content,
        "F2",
        10.0,
        right_qr_x,
        qr_bottom_y + QR_BOX_PT + 10.0,
        "Image Repository Password QR",
    );
    draw_qr_code(&mut content, image_qr, right_qr_x, qr_bottom_y, QR_BOX_PT);

    draw_horizontal_rule(&mut content, MARGIN_X, 370.0, PAGE_WIDTH_PT - MARGIN_X);

    draw_text(
        &mut content,
        "F2",
        12.0,
        MARGIN_X,
        352.0,
        "Emergency Restore Instructions",
    );
    let instructions = [
        (
            "F1",
            10.0,
            334.0,
            "Step 1: Stop prakari-server on the office PC before restoring the database.",
        ),
        (
            "F1",
            10.0,
            316.0,
            "Step 2: Get read credentials from Prakari support (office credentials are write-only).",
        ),
        (
            "F1",
            10.0,
            298.0,
            "Step 3: Restore the age-encrypted database with prakari-admin or stock age / rage CLI:",
        ),
        (
            "F3",
            7.8,
            283.0,
            "prakari-admin managed-backup restore-db --db <office.sqlite> \\",
        ),
        (
            "F3",
            7.8,
            271.0,
            "  --bucket-dir <bucket> --object <key> --db-key <age-key>",
        ),
        (
            "F3",
            7.8,
            257.0,
            "age -d -i <key-file> <snapshot.sqlite.age> > office.sqlite   (or rage -d -i <key-file> ...)",
        ),
        (
            "F1",
            10.0,
            237.0,
            "Step 4: Restore the rustic/restic image repository using the Image Repository Password:",
        ),
        (
            "F3",
            7.8,
            222.0,
            "prakari-admin managed-backup restore-images --practice-id <id> --to <share-dir> \\",
        ),
        (
            "F3",
            7.8,
            210.0,
            "  --bucket-dir <bucket> --image-password <pwd>",
        ),
        (
            "F3",
            7.8,
            196.0,
            "RESTIC_PASSWORD=<pwd> restic -r <bucket>/practices/<id>/images restore latest --target <share-dir>",
        ),
        (
            "F1",
            10.0,
            174.0,
            "Step 5: Verify files, restart prakari-server, sign in, and confirm recent visits and images.",
        ),
        (
            "F1",
            9.5,
            150.0,
            "Security notice: Anyone holding these keys and bucket read access can decrypt practice PHI.",
        ),
        (
            "F1",
            9.5,
            136.0,
            "If this sheet is lost or compromised, rotate managed backup keys and print a new sheet.",
        ),
    ];
    for (font, size, y, line) in instructions {
        draw_text(&mut content, font, size, MARGIN_X, y, line);
    }

    content
}

fn draw_horizontal_rule(out: &mut String, x_start: f64, y: f64, x_end: f64) {
    let _ = writeln!(out, "{x_start:.2} {y:.2} m {x_end:.2} {y:.2} l S");
}

fn draw_text(out: &mut String, font: &str, size: f64, x: f64, y: f64, text: &str) {
    let escaped = escape_pdf_string(text);
    let _ = writeln!(
        out,
        "BT /{font} {size:.1} Tf {x:.2} {y:.2} Td ({escaped}) Tj ET"
    );
}

fn draw_qr_code(out: &mut String, code: &QrCode, origin_x: f64, origin_y: f64, box_size: f64) {
    let width = code.width();
    let total_modules = width + QR_QUIET_MODULES * 2;
    let module_pt = box_size / (total_modules as f64);

    let _ = writeln!(
        out,
        "1 1 1 rg {origin_x:.2} {origin_y:.2} {box_size:.2} {box_size:.2} re f"
    );
    let _ = writeln!(
        out,
        "0 0 0 RG 0.5 w {origin_x:.2} {origin_y:.2} {box_size:.2} {box_size:.2} re S"
    );
    let _ = writeln!(out, "0 0 0 rg");

    for row in 0..width {
        for col in 0..width {
            if code[(col, row)] == Color::Dark {
                let x = origin_x + ((col + QR_QUIET_MODULES) as f64) * module_pt;
                let flipped_row = width - 1 - row;
                let y = origin_y + ((flipped_row + QR_QUIET_MODULES) as f64) * module_pt;
                let _ = writeln!(out, "{x:.2} {y:.2} {module_pt:.2} {module_pt:.2} re f");
            }
        }
    }
}

fn escape_pdf_string(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '(' => escaped.push_str("\\("),
            ')' => escaped.push_str("\\)"),
            c if c.is_ascii() && !c.is_ascii_control() => escaped.push(c),
            c if c.is_whitespace() => escaped.push(' '),
            _ => escaped.push('?'),
        }
    }
    escaped
}

fn assemble_single_page_pdf(content_stream: &str) -> Vec<u8> {
    let mut pdf = Vec::with_capacity(content_stream.len() + 2048);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
        format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_WIDTH_PT:.0} {PAGE_HEIGHT_PT:.0}] /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R >> >> /Contents 7 0 R >>\nendobj\n"
        ),
        "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>\nendobj\n"
            .to_string(),
        "6 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>\nendobj\n".to_string(),
        format!(
            "7 0 obj\n<< /Length {} >>\nstream\n{content_stream}endstream\nendobj\n",
            content_stream.len()
        ),
    ];

    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(pdf.len());
        pdf.extend_from_slice(object.as_bytes());
    }

    let xref_offset = pdf.len();
    let mut trailer = String::new();
    let _ = writeln!(trailer, "xref");
    let _ = writeln!(trailer, "0 {}", objects.len() + 1);
    let _ = writeln!(trailer, "0000000000 65535 f ");
    for offset in offsets {
        let _ = writeln!(trailer, "{offset:010} 00000 n ");
    }
    let _ = writeln!(trailer, "trailer");
    let _ = writeln!(trailer, "<< /Size {} /Root 1 0 R >>", objects.len() + 1);
    let _ = writeln!(trailer, "startxref");
    let _ = writeln!(trailer, "{xref_offset}");
    let _ = writeln!(trailer, "%%EOF");
    pdf.extend_from_slice(trailer.as_bytes());
    pdf
}
