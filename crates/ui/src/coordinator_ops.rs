use std::sync::Arc;

use futures::SinkExt;
use futures::channel::mpsc as futures_mpsc;
use yali_core::{
    AppCommand, CancellationToken, ChatMessage, Conversation, ConversationId, HardwareProbe,
    InferenceProvider, InferenceRequest, MessageId, Role,
};
use yali_hardware::SystemHardwareProbe;

use crate::coordinator::{CoordinatorWorker, OFFLOAD_KEY};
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
            AppCommand::SelectConversation { .. } => Ok(()),
            AppCommand::DeleteConversation { conversation_id } => self
                .repo
                .delete_conversation(&conversation_id)
                .await
                .map_err(|e| e.to_string()),
            AppCommand::UpdateGenerationParams {
                conversation_id,
                params,
            } => {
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
            AppCommand::CancelGeneration { request_id } => {
                if let Some(token) = self.active_cancels.remove(&request_id) {
                    token.cancel();
                }
                Ok(())
            }
            AppCommand::ProbeHardware => self.probe_hardware_async(output).await,
            AppCommand::RefreshModels { backend } => self.refresh_models(backend, output).await,
            AppCommand::SendMessage {
                request_id,
                conversation_id,
                model_id,
                content,
            } => {
                self.dispatch_core_send(request_id, conversation_id, model_id, content)
                    .await
            }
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
        let msg_id = MessageId::new(format!("msg-{now}-{}", request_id.as_u64()))
            .map_err(|e| e.to_string())?;
        conv.messages.push(ChatMessage {
            id: msg_id,
            conversation_id,
            role: Role::User,
            content,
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
        self.start_stream(conv, request).await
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
        self.offload_plans.remove(&model_id);
        let _ = self
            .repo
            .save_setting(OFFLOAD_KEY, &self.offload_plans)
            .await;
        self.repo
            .delete_model(&model_id)
            .await
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn start_stream(
        &mut self,
        conversation: Conversation,
        request: InferenceRequest,
    ) -> Result<(), String> {
        self.repo
            .save_conversation(&conversation)
            .await
            .map_err(|e| e.to_string())?;
        let cancel = CancellationToken::new();
        self.active_cancels
            .insert(request.request_id, cancel.clone());
        let provider = self.provider.clone();
        let sink = Arc::clone(&self.stream_sink);
        tokio::spawn(async move {
            let _ = provider.stream_chat(request, sink, cancel).await;
        });
        Ok(())
    }
}
