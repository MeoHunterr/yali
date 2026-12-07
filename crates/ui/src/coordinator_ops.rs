use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_core::{
    AppCommand, CancellationToken, ChatMessage, Conversation, ConversationId, EventSink,
    HardwareProbe, InferenceRequest, MessageId, RetrievalSummary, Role, TextAttachment,
};
use yali_hardware::SystemHardwareProbe;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY};
use crate::coordinator_turns::InFlightTurn;
use crate::message::{CoordinatorEvent, UiMessage};
use crate::state::now_unix_ms;

impl CoordinatorWorker {
    pub(crate) async fn handle_core_command(
        &mut self,
        cmd: AppCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            AppCommand::CreateConversation {
                title,
                model_id,
                params,
            } => {
                self.create_stored_conversation(title, model_id, params)
                    .await
            }
            AppCommand::SelectConversation { conversation_id } => {
                self.select_stored_conversation(&conversation_id).await
            }
            AppCommand::DeleteConversation { conversation_id } => self
                .repo
                .delete_conversation(&conversation_id)
                .await
                .map_err(|e| e.to_string()),
            AppCommand::UpdateGenerationParams {
                conversation_id,
                params,
            } => {
                self.sync_engine_spec(
                    params.context_length,
                    params.flash_attention,
                    params.kv_cache_quant,
                );
                self.mutate_stored_conversation(&conversation_id, |c| c.params = params)
                    .await
            }
            AppCommand::SelectModel {
                conversation_id,
                model_id,
            } => {
                self.mutate_stored_conversation(&conversation_id, |c| c.model_id = Some(model_id))
                    .await
            }
            AppCommand::UnloadModel => self.unload_active_model().await,
            AppCommand::CancelGeneration { request_id } => {
                if let Some(token) = self.active_cancels.remove(&request_id) {
                    token.cancel();
                }
                Ok(())
            }
            AppCommand::ProbeHardware => self.probe_hardware_async(output).await,
            AppCommand::RefreshModels { backend } => self.refresh_models(backend, output).await,
            other => self.handle_hub_core_command(other, output).await,
        }
    }

    async fn select_stored_conversation(&mut self, id: &ConversationId) -> Result<(), String> {
        if let Ok(Some(conv)) = self.repo.load_conversation(id).await {
            self.sync_engine_spec(
                conv.params.context_length,
                conv.params.flash_attention,
                conv.params.kv_cache_quant,
            );
        }
        Ok(())
    }

    async fn handle_hub_core_command(
        &mut self,
        cmd: AppCommand,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        match cmd {
            AppCommand::SendMessage {
                request_id,
                conversation_id,
                model_id,
                content,
            } => {
                self.dispatch_core_send(request_id, conversation_id, model_id, content)
                    .await
            }
            AppCommand::SearchHub { query } => {
                self.dispatch_hub_search(query);
                Ok(())
            }
            AppCommand::InspectHubModel { repo_id } => {
                self.dispatch_hub_inspect(repo_id);
                Ok(())
            }
            AppCommand::PauseDownload { download_id } => self.pause_download(download_id).await,
            AppCommand::ResumeDownload { download_id } => self.resume_download(download_id).await,
            AppCommand::CancelDownload { download_id } => self.cancel_download(download_id).await,
            AppCommand::InstallEngine { backend } => {
                self.dispatch_engine_install(backend);
                Ok(())
            }
            AppCommand::StartApiServer { config } => self.start_api_server(config, output).await,
            AppCommand::StopApiServer => self.stop_api_server(output).await,
            AppCommand::SetThemeMode { mode } => self
                .repo
                .save_theme_mode(mode)
                .await
                .map_err(|e| e.to_string()),
            _ => Ok(()),
        }
    }

    async fn create_stored_conversation(
        &self,
        title: String,
        model_id: Option<String>,
        params: yali_core::GenerationParams,
    ) -> Result<(), String> {
        let now = now_unix_ms();
        let id = ConversationId::new(format!("conv-{now}")).map_err(|e| e.to_string())?;
        let conv = Conversation {
            id,
            title,
            model_id,
            params,
            messages: Vec::new(),
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        };
        self.repo
            .save_conversation(&conv)
            .await
            .map_err(|e| e.to_string())
    }

    async fn mutate_stored_conversation(
        &self,
        id: &ConversationId,
        mutate: impl FnOnce(&mut Conversation),
    ) -> Result<(), String> {
        if let Some(mut conv) = self
            .repo
            .load_conversation(id)
            .await
            .map_err(|e| e.to_string())?
        {
            mutate(&mut conv);
            conv.updated_at_unix_ms = now_unix_ms().max(conv.created_at_unix_ms);
            self.repo
                .save_conversation(&conv)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn probe_hardware_async(
        &mut self,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let profile = tokio::task::spawn_blocking(|| SystemHardwareProbe.probe())
            .await
            .map_err(|e| format!("hardware probe join error: {e}"))?
            .map_err(|e| e.to_string())?;
        self.hardware = Some(profile.clone());
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::HardwareUpdated(
                profile,
            )))
            .await;
        Ok(())
    }

    async fn dispatch_core_send(
        &mut self,
        request_id: yali_core::RequestId,
        conversation_id: ConversationId,
        model_id: String,
        content: String,
    ) -> Result<(), String> {
        let model = self
            .repo
            .get_model(&model_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("model not found: {model_id}"))?;
        let mut conv = self
            .repo
            .load_conversation(&conversation_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("conversation not found: {conversation_id}"))?;
        let now = now_unix_ms().max(conv.updated_at_unix_ms);
        let req_seq = request_id.as_u64();
        let user_msg_id =
            MessageId::new(format!("msg-user-{now}-{req_seq}")).map_err(|e| e.to_string())?;
        let asst_msg_id =
            MessageId::new(format!("msg-asst-{now}-{req_seq}")).map_err(|e| e.to_string())?;
        if conv.messages.is_empty() && crate::title_summary::is_default_chat_title(&conv.title) {
            conv.title = crate::title_summary::summarize_title(&content);
        }
        conv.messages.push(ChatMessage {
            id: user_msg_id,
            conversation_id: conversation_id.clone(),
            role: Role::User,
            content,
            images: Vec::new(),
            reasoning_content: None,
            metrics: None,
            created_at_unix_ms: now,
        });
        conv.updated_at_unix_ms = now;
        let offload_plan = self.offload_plans.get(&model.id).copied();
        let request = InferenceRequest {
            request_id,
            model,
            messages: conv.messages.clone(),
            params: conv.params.clone(),
            offload_plan,
        };
        self.in_flight_turns.insert(
            request_id,
            InFlightTurn::new(conversation_id, asst_msg_id, now.saturating_add(1)),
        );
        self.start_stream(conv, request, false).await
    }

    pub(crate) async fn search_conversations(
        &self,
        query: String,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let matches = self
            .repo
            .search_conversations(&query)
            .await
            .map_err(|e| e.to_string())?;
        let matching_ids = matches.into_iter().map(|c| c.id).collect();
        let _ = output
            .send(UiMessage::Coordinator(CoordinatorEvent::SearchCompleted {
                query,
                matching_ids,
            }))
            .await;
        Ok(())
    }

    pub(crate) async fn delete_model_entry(&mut self, model_id: String) -> Result<(), String> {
        let model_location = self
            .repo
            .get_model(&model_id)
            .await
            .ok()
            .flatten()
            .map(|m| m.location);
        self.offload_plans.remove(&model_id);
        let _ = self
            .repo
            .save_setting(OFFLOAD_KEY, &self.offload_plans)
            .await;
        self.repo
            .delete_model(&model_id)
            .await
            .map_err(|e| e.to_string())?;
        let _ = self
            .download_manager
            .clear_completed_for_model(&model_id, model_location.as_deref())
            .await;
        Ok(())
    }

    pub(crate) async fn unload_active_model(&mut self) -> Result<(), String> {
        if let Some(token) = self.startup_warm_cancel.take() {
            token.cancel();
        }
        for (_, token) in self.active_cancels.drain() {
            token.cancel();
        }
        if let Some(unified) = &self.unified_provider {
            unified.llama_manager().cancel_active_boot();
            unified.shutdown().await.map_err(|e| e.to_string())?;
        }
        self.settings.active_model_id = None;
        self.repo
            .save_setting(crate::coordinator::SETTINGS_KEY, &self.settings)
            .await
            .map_err(|e| e.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_stream_with_docs(
        &mut self,
        mut conversation: Conversation,
        mut request: InferenceRequest,
        user_message_id: MessageId,
        raw_prompt: String,
        documents: Vec<TextAttachment>,
        sync_messages: bool,
        output: &mut futures_mpsc::Sender<UiMessage>,
    ) -> Result<(), String> {
        let effective_ctx = request
            .model
            .gguf
            .as_ref()
            .map_or(request.params.context_length, |g| {
                request.params.context_length.min(g.context_length.max(1))
            });
        let retrieved = tokio::task::spawn_blocking(move || {
            yali_storage::retrieve_relevant_document_context(&raw_prompt, &documents, effective_ctx)
        })
        .await
        .map_err(|e| format!("document retrieval task failed: {e}"))?
        .map_err(|e| format!("document retrieval failed: {e}"))?;

        if let Some(msg) = conversation
            .messages
            .iter_mut()
            .find(|m| m.id == user_message_id)
        {
            msg.content.clone_from(&retrieved.formatted_prompt);
        }
        if let Some(msg) = request
            .messages
            .iter_mut()
            .find(|m| m.id == user_message_id)
        {
            msg.content.clone_from(&retrieved.formatted_prompt);
        }
        let badges: Vec<String> = retrieved
            .summaries
            .iter()
            .map(RetrievalSummary::badge_label)
            .collect();
        let _ = output
            .send(UiMessage::Coordinator(
                CoordinatorEvent::MessageRetrievalApplied {
                    conversation_id: conversation.id.clone(),
                    message_id: user_message_id,
                    content: retrieved.formatted_prompt,
                    badges,
                },
            ))
            .await;
        self.start_stream(conversation, request, sync_messages)
            .await
    }

    pub(crate) async fn start_stream(
        &mut self,
        conversation: Conversation,
        request: InferenceRequest,
        sync_messages: bool,
    ) -> Result<(), String> {
        self.sync_engine_spec(
            request.params.context_length,
            request.params.flash_attention,
            request.params.kv_cache_quant,
        );
        let cancel = CancellationToken::new();
        self.active_cancels
            .insert(request.request_id, cancel.clone());
        let provider = Arc::clone(&self.provider);
        let sink: Arc<dyn EventSink> = Arc::clone(&self.stream_sink) as Arc<dyn EventSink>;
        tokio::spawn(async move {
            let _ = provider.stream_chat(request, sink, cancel).await;
        });
        if sync_messages {
            self.repo
                .sync_conversation_messages(&conversation)
                .await
                .map_err(|e| e.to_string())?;
        } else {
            self.repo
                .save_conversation(&conversation)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
