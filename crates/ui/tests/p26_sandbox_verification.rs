#![allow(clippy::too_many_lines)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use yali_backend::{
    BackendConfig, LlamaServerConfig, UnifiedInferenceProvider, bounded_event_channel,
    generate_server_api_key,
};
use yali_core::{
    BackendKind, CancellationToken, ChatMessage, ConversationId, EventSink, GenerationParams,
    InferenceProvider, InferenceRequest, KvCacheQuant, MessageId, ModelDescriptor, RequestId, Role,
    StreamEvent, TextAttachment, estimate_text_tokens, parse_retrieval_badges,
};
use yali_storage::{extract_pdf_text, retrieve_relevant_document_context};

fn sandbox_root() -> anyhow::Result<PathBuf> {
    if let Ok(explicit) = std::env::var("YALI_P26_SANDBOX_DIR")
        && !explicit.trim().is_empty()
    {
        let dir = PathBuf::from(explicit);
        fs::create_dir_all(&dir)?;
        return Ok(dir);
    }
    let dir = std::env::temp_dir().join(format!("yali_p26_verify_ci_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn build_multipage_flate_pdf(pages: &[String]) -> anyhow::Result<Vec<u8>> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    for (idx, text) in pages.iter().enumerate() {
        let mut stream = String::from("BT\n/F1 11 Tf\n");
        for line in text.lines() {
            let esc = line
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            stream.push_str(&format!("0 -14 Td ({esc}) Tj\n"));
        }
        stream.push_str("ET\n");
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(stream.as_bytes())?;
        let compressed = enc.finish()?;
        let obj = idx + 1;
        pdf.extend_from_slice(
            format!(
                "{obj} 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n",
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

#[tokio::test]
async fn p26_multipage_pdf_and_vietnamese_code_bm25_rag_under_4k_ctx() -> anyhow::Result<()> {
    let root = sandbox_root()?;

    let mut pages = Vec::new();
    for p in 1..=60 {
        if p == 37 {
            pages.push(
                "# Section 37: Photodiode Voltage Cutoff Spec\n\
                 The primary safety cutoff voltage is exactly 742 mV (code ERR_PHOTODIODE_742).\n\
                 Always verify the 742 mV threshold before enabling the high-current rail."
                    .to_owned(),
            );
        } else {
            pages.push(format!(
                "# Section {p}: Routine Chassis Telemetry\n\
                 Page {p} documents standard cooling fan PWM curves, housing screw torque, \
                 and routine periodic diagnostic logs with no electrical cutoff thresholds."
            ));
        }
    }
    let pdf_path = root.join("spec-60p.pdf");
    fs::write(&pdf_path, build_multipage_flate_pdf(&pages)?)?;
    let pdf_bytes = fs::read(&pdf_path)?;
    let extracted_pdf = extract_pdf_text(&pdf_bytes)?;
    assert!(extracted_pdf.contains("ERR_PHOTODIODE_742"));

    let mut vn_code = String::new();
    for i in 1..=35 {
        vn_code.push_str(&format!(
            "pub fn routine_metric_{i}() -> u32 {{\n    // Thong so van hanh dinh ky cho kenh {i}.\n    {i} * 10\n}}\n\n"
        ));
    }
    vn_code.push_str(
        "pub fn nguong_dien_ap_ngat_mv() -> u32 {\n\
         // Ngưỡng điện áp ngắt bảo vệ quang điện là 742 mV (mã ERR_PHOTODIODE_742).\n\
         742\n\
         }\n\n",
    );
    let code_path = root.join("firmware_vn.rs");
    fs::write(&code_path, &vn_code)?;

    let attachments = vec![
        TextAttachment::from_utf8("spec-60p.pdf", extracted_pdf)?,
        TextAttachment::from_utf8("firmware_vn.rs", vn_code)?,
    ];
    let prompt = "What is the photodiode safety cutoff voltage (nguong dien ap ngat) in mV? Reply with the exact number only.";
    let retrieved = retrieve_relevant_document_context(prompt, &attachments, 4096)?;
    assert!(retrieved.used_retrieval);
    assert!(retrieved.formatted_prompt.contains("742 mV"));
    assert!(retrieved.formatted_prompt.contains("ERR_PHOTODIODE_742"));
    assert!(
        estimate_text_tokens(&retrieved.formatted_prompt) < 2500,
        "retrieved prompt must stay well under ctx=4096"
    );

    let badges = parse_retrieval_badges(&retrieved.formatted_prompt);
    assert!(!badges.is_empty());
    assert!(badges.iter().any(|b| b.contains("spec-60p.pdf")));

    let key = generate_server_api_key()?;
    assert!(key.starts_with("sk-yali-"));
    assert_eq!(key.len(), "sk-yali-".len() + 48);

    if std::env::var("YALI_P26_LIVE_LLAMA").as_deref() == Ok("1") {
        verify_live_llama_answer(&retrieved.formatted_prompt).await?;
    }

    if std::env::var("YALI_P26_SANDBOX_DIR").is_err() {
        let _ = fs::remove_dir_all(&root);
    }
    Ok(())
}

async fn verify_live_llama_answer(prompt_with_rag: &str) -> anyhow::Result<()> {
    let (Ok(llama_bin_raw), Ok(model_path_raw)) = (
        std::env::var("YALI_P26_LLAMA_BIN"),
        std::env::var("YALI_P26_MODEL_PATH"),
    ) else {
        return Ok(());
    };
    let llama_bin = PathBuf::from(llama_bin_raw);
    let model_path = PathBuf::from(model_path_raw);
    if !llama_bin.is_file() || !model_path.is_file() {
        return Ok(());
    }
    let provider = UnifiedInferenceProvider::new(BackendConfig {
        default_kind: BackendKind::LlamaServerLocal,
        llama_server: LlamaServerConfig {
            binary_path: llama_bin,
            startup_timeout: Duration::from_secs(45),
            health_poll_interval: Duration::from_millis(100),
            shutdown_timeout: Duration::from_secs(5),
            extra_args: Vec::new(),
        },
        ..BackendConfig::default()
    })?;
    let conv_id = ConversationId::new("p26-live-rag")?;
    let req = InferenceRequest {
        request_id: RequestId::new(26),
        model: ModelDescriptor {
            id: "gemma-3-1b-it-Q8_0".to_owned(),
            display_name: "Gemma 3 1B Q8_0".to_owned(),
            backend: BackendKind::LlamaServerLocal,
            location: model_path.display().to_string(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        },
        messages: vec![ChatMessage {
            id: MessageId::new("m-rag-1")?,
            conversation_id: conv_id,
            parent_id: None,
            role: Role::User,
            content: prompt_with_rag.to_owned(),
            images: Vec::new(),
            reasoning_content: None,
            model_label: None,
            metrics: None,
            created_at_unix_ms: 1,
        }],
        params: GenerationParams {
            temperature: 0.0,
            max_tokens: Some(32),
            context_length: 4096,
            flash_attention: true,
            kv_cache_quant: KvCacheQuant::Q8_0,
            ..GenerationParams::default()
        },
        offload_plan: None,
    };
    let (sink, mut rx) = bounded_event_channel(64);
    let dyn_sink: Arc<dyn EventSink> = sink;
    provider
        .stream_chat(req, dyn_sink, CancellationToken::new())
        .await?;
    let mut answer = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::TokenDelta { delta, .. } = ev {
            answer.push_str(&delta);
        }
    }
    provider.shutdown().await?;
    eprintln!("[P26 LIVE BM25 RAG ANSWER]: {:?}", answer.trim());
    assert!(
        answer.contains("742"),
        "expected live llama-server answer to contain '742', got: {answer:?}"
    );
    Ok(())
}
