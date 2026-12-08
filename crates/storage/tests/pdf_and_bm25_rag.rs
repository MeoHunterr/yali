use std::error::Error;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use yali_core::{TextAttachment, estimate_text_tokens, parse_retrieval_badges};
use yali_storage::{extract_pdf_text, has_pdf_magic_header, retrieve_relevant_document_context};

fn build_synthetic_flate_pdf(pages: &[&str]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    for (idx, page_text) in pages.iter().enumerate() {
        let mut content = String::from("BT\n/F1 12 Tf\n");
        for line in page_text.lines() {
            let escaped = line
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            content.push_str(&format!("0 -14 Td ({escaped}) Tj\n"));
        }
        content.push_str("ET\n");
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(content.as_bytes())?;
        let compressed = enc.finish()?;
        let obj_num = idx + 1;
        pdf.extend_from_slice(
            format!(
                "{obj_num} 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n",
                compressed.len()
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(&compressed);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }
    pdf.extend_from_slice(b"%%EOF\n");
    Ok(pdf)
}

#[test]
fn extracts_flate_pdf_utf16be_and_rejects_invalid_or_empty_pdfs() -> Result<(), Box<dyn Error>> {
    let pdf = build_synthetic_flate_pdf(&[
        "Chapter 1: Architecture Overview\nYali renders native GPU frames (60-120 Hz).",
        "Chapter 2: Thermal Guard\nShutdown threshold is 87 degrees Celsius.",
    ])?;
    assert!(has_pdf_magic_header(&pdf));
    let extracted = extract_pdf_text(&pdf)?;
    assert!(extracted.contains("Architecture Overview"));
    assert!(extracted.contains("(60-120 Hz)"));
    assert!(extracted.contains("Shutdown threshold is 87 degrees Celsius."));

    // UTF-16BE hex string with Vietnamese diacritics ("Điện áp 12V")
    let utf16_pdf = b"%PDF-1.4\n1 0 obj\n<< /Length 64 >>\nstream\nBT\n<FEFF011000691EC7006E002000E100700020003100320056> Tj\nET\nendstream\nendobj\n%%EOF\n";
    let vn = extract_pdf_text(utf16_pdf)?;
    assert!(vn.contains("Điện áp 12V"), "extracted: {vn}");

    assert!(!has_pdf_magic_header(b"not a pdf file"));
    assert!(extract_pdf_text(b"not a pdf file").is_err());

    let empty_img_pdf = b"%PDF-1.4\n1 0 obj\n<< /Subtype /Image /Filter /DCTDecode /Length 4 >>\nstream\n\xFF\xD8\xFF\xD9\nendstream\nendobj\n%%EOF\n";
    assert!(extract_pdf_text(empty_img_pdf).is_err());
    Ok(())
}

#[test]
fn small_file_uses_inline_document_block_with_escaped_fences() -> Result<(), Box<dyn Error>> {
    let file = TextAttachment::from_utf8("notes.md", "Snippet:\n```rust\nlet k = 42;\n```")?;
    let ctx = retrieve_relevant_document_context("Explain k", &[file], 4096)?;
    assert!(!ctx.used_retrieval);
    assert!(ctx.summaries.is_empty());
    assert!(
        ctx.formatted_prompt
            .contains("<document name=\"notes.md\">\n````markdown\n")
    );
    assert!(
        ctx.formatted_prompt
            .contains("\n````\n</document>\n\nExplain k")
    );
    assert!(parse_retrieval_badges(&ctx.formatted_prompt).is_empty());
    Ok(())
}

#[test]
fn large_vietnamese_and_code_doc_uses_fts5_bm25_and_fits_4k_ctx() -> Result<(), Box<dyn Error>> {
    let mut big_doc = String::new();
    for i in 1..=45 {
        big_doc.push_str(&format!(
            "# Section {i}: General Telemetry Module\n\
             This section describes routine heartbeat counters, ring buffer pointers, \
             and periodic frame scheduling metrics for subsystem {i}. \
             Standard diagnostic polling operates every 500 milliseconds without alerting.\n\n"
        ));
    }
    big_doc.push_str(
        "# Section 46: Cấu hình nguồn điện và ngưỡng quá nhiệt\n\
         Hệ thống bảo vệ điện áp lõi sẽ tự động kích hoạt chế độ hạ xung khi nhiệt độ \
         vượt quá ngưỡng 91 độ C với mã lỗi ERR_THERMAL_91C trong thanh ghi bảo vệ.\n\n\
         pub fn thermal_guard_threshold_celsius() -> u32 {\n    91\n}\n\n",
    );
    for i in 47..=70 {
        big_doc.push_str(&format!(
            "# Section {i}: Archived Appendix\n\
             Routine archival notes and compliance footnotes for audit ledger {i}.\n\n"
        ));
    }

    let attachment = TextAttachment::from_utf8("manual-spec.pdf", big_doc)?;
    assert!(estimate_text_tokens(&attachment.content) > 2000);

    // Diacritic-stripped Vietnamese + punctuation/FTS-operator stress test
    let prompt = "Nguong qua nhiet dien ap (ERR_THERMAL_91C)? NOT \"OR\" * :";
    let ctx = retrieve_relevant_document_context(prompt, &[attachment], 4096)?;
    assert!(ctx.used_retrieval);
    assert_eq!(ctx.summaries.len(), 1);
    assert_eq!(ctx.summaries[0].filename, "manual-spec.pdf");
    assert!(ctx.summaries[0].retrieved_sections >= 1);
    assert!(
        ctx.formatted_prompt.contains("ERR_THERMAL_91C"),
        "expected BM25 to retrieve section 46"
    );
    assert!(
        ctx.formatted_prompt
            .contains("thermal_guard_threshold_celsius")
    );
    assert!(
        estimate_text_tokens(&ctx.formatted_prompt) < 2400,
        "retrieved context must stay comfortably inside ctx=4096"
    );

    let badges = parse_retrieval_badges(&ctx.formatted_prompt);
    assert_eq!(badges.len(), 1);
    assert!(badges[0].starts_with("Retrieved "));
    assert!(badges[0].ends_with("from manual-spec.pdf"));
    Ok(())
}

#[test]
fn pdf_multi_stream_decompression_bomb_is_strictly_bounded_and_fast() -> Result<(), Box<dyn Error>>
{
    let raw_bomb = vec![b'A'; 17 * 1024 * 1024];
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw_bomb)?;
    let compressed_bomb = enc.finish()?;
    assert!(
        compressed_bomb.len() < 32 * 1024,
        "17 MiB zeros/As should compress under 32 KiB"
    );

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    for i in 1..=64 {
        pdf.extend_from_slice(
            format!(
                "{i} 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n",
                compressed_bomb.len()
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(&compressed_bomb);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }
    pdf.extend_from_slice(b"%%EOF\n");
    assert!(pdf.len() <= 2 * 1024 * 1024);

    let started = std::time::Instant::now();
    let res = extract_pdf_text(&pdf);
    let elapsed = started.elapsed();
    assert!(res.is_err(), "bomb PDF has no extractable text");
    assert!(
        elapsed.as_millis() < 200,
        "64x17 MiB PDF bomb took {} ms (budget < 200 ms)",
        elapsed.as_millis()
    );
    Ok(())
}

#[test]
fn uncompressed_pdf_stream_with_flags_dict_extracts_cleanly() -> Result<(), Box<dyn Error>> {
    let stream = b"BT\n/F1 12 Tf\n(Uncompressed Flags 4 Text) Tj\nET\n";
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n1 0 obj\n");
    pdf.extend_from_slice(
        format!(
            "<< /Length {} /Flags 4 /Float 1.5 /Flatness 0 >>\nstream\n",
            stream.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(stream);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");

    let text = extract_pdf_text(&pdf)?;
    assert!(
        text.contains("Uncompressed Flags 4 Text"),
        "expected uncompressed stream text, got: {text}"
    );
    Ok(())
}

#[test]
fn bm25_heading_match_outranks_body_only_match() -> Result<(), Box<dyn Error>> {
    let mut doc = String::new();
    for i in 1..=35 {
        doc.push_str(&format!(
            "# Section {i}: Routine Diagnostics\n\
             Standard telemetry log entries and buffer polling details for subsystem {i}. \
             Background health checks execute continuously across all idle worker threads.\n\n"
        ));
    }
    doc.push_str(
        "# Section 36: General Notes\n\
         This miscellaneous paragraph mentions zephyrscale once inside routine body text \
         among unrelated operational notes and ordinary configuration instructions.\n\n",
    );
    for i in 37..=70 {
        doc.push_str(&format!(
            "# Section {i}: Appendix Ledger\n\
             Standard archival notes and compliance ledger references for block {i}.\n\n"
        ));
    }
    doc.push_str(
        "# Section 71: Zephyrscale Architecture\n\
         Primary specification details for the target module and its wiring invariants.\n\n",
    );

    let att = TextAttachment::from_utf8("ranking.md", doc)?;
    // Use ctx_size = 512 so retrieval budget fits only the single top-ranked chunk (~230 tokens).
    let ctx = retrieve_relevant_document_context("zephyrscale", &[att], 512)?;
    assert!(ctx.used_retrieval);
    assert!(
        ctx.formatted_prompt.contains("Zephyrscale Architecture"),
        "heading match must outrank body-only match; got:\n{}",
        ctx.formatted_prompt
    );
    Ok(())
}

#[test]
fn flate_pdf_with_nested_decode_parms_dictionary_extracts_cleanly() -> Result<(), Box<dyn Error>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(b"BT /F1 12 Tf (Nested dictionary OK) Tj ET")?;
    let compressed = enc.finish()?;
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n1 0 obj\n<< /Filter /FlateDecode /DecodeParms << /Columns 1 /Predictor 12 >> /Length ");
    pdf.extend_from_slice(compressed.len().to_string().as_bytes());
    pdf.extend_from_slice(b" >>\nstream\n");
    pdf.extend_from_slice(&compressed);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");

    let text = extract_pdf_text(&pdf)?;
    assert!(text.contains("Nested dictionary OK"), "got: {text:?}");
    Ok(())
}
