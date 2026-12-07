use std::time::Duration;

use iced::Task;
use iced::widget::markdown;
use yali_core::{
    AppCommand, DownloadId, DownloadJob, DownloadState, HubSortOrder, ModelCapability,
};
use yali_hub::pick_default_quant;

use crate::message::{ActiveView, CoordinatorCommand, CoordinatorEvent, UiMessage};
use crate::state::{AppState, now_unix_ms};

const HUB_SEARCH_DEBOUNCE_MS: u64 = 320;

impl AppState {
    pub(crate) fn switch_view(&mut self, view: ActiveView) {
        self.layout.model_switcher_open = false;
        self.hub.download_drawer_open = false;
        self.pending_confirm = None;
        if self.active_view != view {
            self.active_view = view;
            self.clear_toast();
        }
        if view == ActiveView::ModelSearch && !self.hub.initial_search_requested {
            self.hub.initial_search_requested = true;
            self.trigger_hub_search();
        }
    }

    pub(crate) fn handle_hub_task_message(&mut self, message: UiMessage) -> Task<UiMessage> {
        match message {
            UiMessage::HubSearchQueryChanged(query) => {
                self.hub.search_query = query;
                self.hub.search_revision = self.hub.search_revision.saturating_add(1);
                let rev = self.hub.search_revision;
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(HUB_SEARCH_DEBOUNCE_MS)).await;
                        rev
                    },
                    UiMessage::HubSearchDebounceFired,
                )
            }
            UiMessage::HubCopyRepoId(repo_id) => {
                self.hub.copied_repo_id = Some(repo_id.clone());
                self.show_notice(format!("Copied repo ID: {repo_id}"));
                iced::clipboard::write(repo_id)
            }
            other => {
                self.handle_hub_sync_message(other);
                Task::none()
            }
        }
    }

    fn handle_hub_sync_message(&mut self, message: UiMessage) {
        match message {
            UiMessage::SelectLibraryTab(tab) => {
                self.hub.library_tab = tab;
                self.hub.download_drawer_open = false;
                self.switch_view(ActiveView::Library);
            }
            UiMessage::HubSearchDebounceFired(rev) => {
                if rev == self.hub.search_revision {
                    self.trigger_hub_search();
                }
            }
            UiMessage::HubSearchSubmit => self.trigger_hub_search(),
            UiMessage::HubFitsDeviceToggled(v) => {
                self.hub.fits_device_only = v;
                self.hub.rebuild_result_cache(self.hardware.as_ref());
                self.trigger_hub_search();
            }
            UiMessage::HubCapabilityToggled(cap) => {
                self.hub.capability_filter = if self.hub.capability_filter == Some(cap) {
                    None
                } else {
                    Some(cap)
                };
                self.hub.rebuild_result_cache(self.hardware.as_ref());
                self.trigger_hub_search();
            }
            UiMessage::HubFamilyFilterSelected(family) => {
                self.hub.family_filter = if family.is_some() && self.hub.family_filter == family {
                    None
                } else {
                    family
                };
                self.hub.rebuild_result_cache(self.hardware.as_ref());
            }
            UiMessage::HubRefreshFeed => {
                self.hub.refresh_seed = self.hub.refresh_seed.wrapping_add(1);
                self.trigger_hub_search_with_options(true);
            }
            UiMessage::HubSortChanged(opt) => {
                self.hub.sort_order = opt.0;
                self.trigger_hub_search();
            }
            UiMessage::HubClearFilters => self.clear_hub_filters(),
            UiMessage::HubToggleRecommendationsExpanded => {
                self.hub.recommendations_expanded = !self.hub.recommendations_expanded;
                self.hub.rebuild_result_cache(self.hardware.as_ref());
            }
            UiMessage::HubSelectModel(repo_id) => self.select_hub_model(repo_id),
            UiMessage::HubSelectQuant(label) => self.hub.selected_quant_label = Some(label),
            other => self.handle_download_and_hub_settings(other),
        }
    }

    fn clear_hub_filters(&mut self) {
        self.hub.fits_device_only = false;
        self.hub.capability_filter = None;
        self.hub.family_filter = None;
        self.hub.recommendations_expanded = false;
        self.hub.sort_order = HubSortOrder::Trending;
        self.hub.rebuild_result_cache(self.hardware.as_ref());
        self.trigger_hub_search();
    }

    fn handle_download_and_hub_settings(&mut self, message: UiMessage) {
        match message {
            UiMessage::HubStartDownload {
                repo_id,
                quant_label,
            } => self.start_hub_download(&repo_id, &quant_label),
            UiMessage::PauseDownload(id) => self.transition_download(id, DownloadState::Paused),
            UiMessage::ResumeDownload(id) => self.transition_download(id, DownloadState::Queued),
            UiMessage::CancelDownload(id) => {
                self.pending_confirm = None;
                self.transition_download(id, DownloadState::Cancelled);
            }
            UiMessage::OpenDownloadedInChat(model_id) => {
                self.apply_active_model(model_id);
                self.switch_view(ActiveView::Chat);
            }
            UiMessage::HfTokenInputChanged(v) => self.hf_token_input = v,
            UiMessage::DefaultModelsDirInputChanged(v) => self.default_models_dir_input = v,
            UiMessage::SaveHubSettings => self.save_hub_settings(),
            UiMessage::ClearHfToken => {
                self.hf_token_input.clear();
                self.save_hub_settings();
            }
            other => self.handle_server_sync_message(other),
        }
    }

    pub(crate) fn trigger_hub_search(&mut self) {
        self.trigger_hub_search_with_options(false);
    }

    fn trigger_hub_search_with_options(&mut self, bypass_cache: bool) {
        self.hub.search_loading = true;
        self.hub.initial_search_requested = true;
        let query = self.hub.current_query();
        if bypass_cache || self.hub.refresh_seed > 0 {
            self.dispatch(CoordinatorCommand::SearchHubWithOptions {
                query,
                refresh_seed: self.hub.refresh_seed,
                bypass_cache,
            });
        } else {
            self.dispatch(CoordinatorCommand::Core(AppCommand::SearchHub { query }));
        }
    }

    fn select_hub_model(&mut self, repo_id: String) {
        self.hub.selected_repo_id = Some(repo_id.clone());
        self.hub.details_loading = true;
        self.hub.copied_repo_id = None;
        self.dispatch(CoordinatorCommand::Core(AppCommand::InspectHubModel {
            repo_id,
        }));
    }

    fn start_hub_download(&mut self, repo_id: &str, quant_label: &str) {
        let Some(details) = self.hub.selected_details.as_ref() else {
            return;
        };
        if details.summary.repo_id != repo_id {
            return;
        }
        let Some(option) = details
            .quant_options
            .iter()
            .find(|q| q.quant_label == quant_label)
            .cloned()
        else {
            return;
        };
        if let Some(existing) = self.hub.active_or_paused_download_for(repo_id, &option) {
            let notice = format!(
                "Download already {} for {}:{}",
                existing.state, existing.repo_id, existing.quant_label
            );
            if self.settings.auto_open_downloads_popover {
                self.hub.download_drawer_open = true;
            }
            self.show_notice(notice);
            return;
        }
        let summary = details.summary.clone();
        let raw_id = self.next_unique_token("dl");
        let Ok(download_id) = DownloadId::new(raw_id) else {
            return;
        };
        let now = now_unix_ms();
        let supports_reasoning = summary.capabilities.contains(&ModelCapability::Reasoning);
        if let Ok(job) = DownloadJob::from_quant_option(
            download_id.clone(),
            summary.repo_id.clone(),
            &option,
            std::path::PathBuf::from(&self.settings.default_models_dir),
            supports_reasoning,
            now,
        ) {
            upsert_local_download(&mut self.hub.downloads, job);
        }
        if self.settings.auto_open_downloads_popover {
            self.hub.download_drawer_open = true;
        }
        self.dispatch(CoordinatorCommand::StartHubDownload {
            download_id,
            summary: Box::new(summary),
            option: Box::new(option),
        });
    }

    fn transition_download(&mut self, id: DownloadId, target_state: DownloadState) {
        if let Some(job) = self.hub.downloads.iter_mut().find(|j| j.id == id) {
            job.state = target_state;
            job.speed_bps = 0;
            job.eta_secs = None;
        }
        let cmd = match target_state {
            DownloadState::Paused => AppCommand::PauseDownload { download_id: id },
            DownloadState::Queued => AppCommand::ResumeDownload { download_id: id },
            _ => AppCommand::CancelDownload { download_id: id },
        };
        self.dispatch(CoordinatorCommand::Core(cmd));
    }

    fn save_hub_settings(&mut self) {
        let default_models_dir = self.default_models_dir_input.trim().to_owned();
        if default_models_dir.is_empty() {
            self.show_error("Default models directory must not be empty.");
            return;
        }
        let hf_token = {
            let trimmed = self.hf_token_input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        self.clear_toast();
        self.dispatch(CoordinatorCommand::SaveHubSettings {
            hf_token,
            default_models_dir,
        });
    }

    pub(crate) fn handle_hub_coordinator_event(&mut self, event: CoordinatorEvent) {
        match event {
            CoordinatorEvent::HubSearchResults { query, results } => {
                if query.query == self.hub.search_query
                    && query.sort == self.hub.sort_order
                    && query.fits_device_only == self.hub.fits_device_only
                    && query.capability == self.hub.capability_filter
                {
                    self.hub.results = results;
                    self.hub.rebuild_result_cache(self.hardware.as_ref());
                    self.hub.search_loading = false;
                }
            }
            CoordinatorEvent::HubModelDetailsLoaded(details) => {
                self.hub.selected_repo_id = Some(details.summary.repo_id.clone());
                self.hub.readme_markdown = (!details.readme_markdown.trim().is_empty())
                    .then(|| markdown::Content::parse(&details.readme_markdown));
                self.hub.selected_details = Some(*details);
                self.hub.refresh_recommended_quant(self.hardware.as_ref());
                self.hub.selected_quant_label = self
                    .hub
                    .recommended_quant
                    .as_ref()
                    .map(|r| r.quant_label.clone())
                    .or_else(|| {
                        self.hub
                            .selected_details
                            .as_ref()
                            .and_then(|d| pick_default_quant(&d.quant_options))
                    });
                self.hub.details_loading = false;
            }
            CoordinatorEvent::DownloadUpdated(job) => {
                upsert_local_download(&mut self.hub.downloads, *job);
            }
            CoordinatorEvent::HubSettingsSaved {
                hf_token_configured,
                default_models_dir,
                notice,
            } => {
                self.hub.hf_token_configured = hf_token_configured;
                self.settings
                    .default_models_dir
                    .clone_from(&default_models_dir);
                self.default_models_dir_input = default_models_dir;
                self.show_notice(notice);
            }
            other => self.handle_server_coordinator_event(other),
        }
    }
}

pub(crate) fn upsert_local_download(downloads: &mut Vec<DownloadJob>, job: DownloadJob) {
    if let Some(existing) = downloads.iter_mut().find(|j| j.id == job.id) {
        *existing = job;
    } else {
        downloads.insert(0, job);
    }
}
