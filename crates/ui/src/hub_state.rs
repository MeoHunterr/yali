use std::time::Duration;

use iced::Task;
use iced::widget::markdown;
use yali_core::{
    AppCommand, DownloadId, DownloadJob, DownloadState, FitVerdict, HardwareProfile,
    HubModelDetails, HubModelSummary, HubSearchQuery, HubSortOrder, ModelCapability, QuantOption,
};

use crate::message::{ActiveView, CoordinatorCommand, CoordinatorEvent, LibraryTab, UiMessage};
use crate::state::{AppState, now_unix_ms};

const HUB_SEARCH_DEBOUNCE_MS: u64 = 320;
const HUB_SEARCH_LIMIT: u32 = 30;

#[derive(Debug)]
pub struct HubState {
    pub search_query: String,
    pub search_revision: u64,
    pub sort_order: HubSortOrder,
    pub fits_device_only: bool,
    pub capability_filter: Option<ModelCapability>,
    pub results: Vec<HubModelSummary>,
    pub search_loading: bool,
    pub initial_search_requested: bool,
    pub selected_repo_id: Option<String>,
    pub selected_details: Option<HubModelDetails>,
    pub selected_quant_label: Option<String>,
    pub readme_markdown: Option<markdown::Content>,
    pub details_loading: bool,
    pub downloads: Vec<DownloadJob>,
    pub download_drawer_open: bool,
    pub library_tab: LibraryTab,
    pub copied_repo_id: Option<String>,
    pub hf_token_configured: bool,
}

impl Default for HubState {
    fn default() -> Self {
        Self {
            search_query: String::new(),
            search_revision: 0,
            sort_order: HubSortOrder::Trending,
            fits_device_only: false,
            capability_filter: None,
            results: Vec::new(),
            search_loading: false,
            initial_search_requested: false,
            selected_repo_id: None,
            selected_details: None,
            selected_quant_label: None,
            readme_markdown: None,
            details_loading: false,
            downloads: Vec::new(),
            download_drawer_open: false,
            library_tab: LibraryTab::Installed,
            copied_repo_id: None,
            hf_token_configured: false,
        }
    }
}

impl HubState {
    pub fn current_query(&self) -> HubSearchQuery {
        HubSearchQuery {
            query: self.search_query.clone(),
            sort: self.sort_order,
            fits_device_only: self.fits_device_only,
            capability: self.capability_filter,
            limit: HUB_SEARCH_LIMIT,
        }
    }

    pub fn visible_results(&self, hardware: Option<&HardwareProfile>) -> Vec<&HubModelSummary> {
        self.results
            .iter()
            .filter(|summary| {
                if let Some(cap) = self.capability_filter
                    && !summary.capabilities.contains(&cap)
                {
                    return false;
                }
                if self.fits_device_only
                    && let (Some(hw), Some(bytes)) = (hardware, estimate_summary_q4_bytes(summary))
                {
                    return FitVerdict::evaluate(hw, bytes, None).fits_on_device();
                }
                true
            })
            .collect()
    }

    pub fn active_download_count(&self) -> usize {
        self.downloads
            .iter()
            .filter(|j| {
                matches!(
                    j.state,
                    DownloadState::Queued | DownloadState::Downloading | DownloadState::Verifying
                )
            })
            .count()
    }

    pub fn download_for(&self, repo_id: &str, quant_label: &str) -> Option<&DownloadJob> {
        self.downloads
            .iter()
            .find(|j| j.repo_id == repo_id && j.quant_label == quant_label)
    }

    pub fn selected_quant(&self) -> Option<&QuantOption> {
        let details = self.selected_details.as_ref()?;
        if let Some(label) = self.selected_quant_label.as_deref()
            && let Some(opt) = details
                .quant_options
                .iter()
                .find(|q| q.quant_label == label)
        {
            return Some(opt);
        }
        details.quant_options.first()
    }
}

impl AppState {
    pub(crate) fn switch_view(&mut self, view: ActiveView) {
        self.layout.model_switcher_open = false;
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
                self.trigger_hub_search();
            }
            UiMessage::HubCapabilityToggled(cap) => {
                self.hub.capability_filter = if self.hub.capability_filter == Some(cap) {
                    None
                } else {
                    Some(cap)
                };
                self.trigger_hub_search();
            }
            UiMessage::HubSortChanged(opt) => {
                self.hub.sort_order = opt.0;
                self.trigger_hub_search();
            }
            UiMessage::HubClearFilters => {
                self.hub.fits_device_only = false;
                self.hub.capability_filter = None;
                self.hub.sort_order = HubSortOrder::Trending;
                self.trigger_hub_search();
            }
            UiMessage::HubSelectModel(repo_id) => self.select_hub_model(repo_id),
            UiMessage::HubSelectQuant(label) => self.hub.selected_quant_label = Some(label),
            other => self.handle_download_and_hub_settings(other),
        }
    }

    fn handle_download_and_hub_settings(&mut self, message: UiMessage) {
        match message {
            UiMessage::HubStartDownload {
                repo_id,
                quant_label,
            } => self.start_hub_download(&repo_id, &quant_label),
            UiMessage::ToggleDownloadDrawer => {
                self.hub.download_drawer_open = !self.hub.download_drawer_open;
            }
            UiMessage::PauseDownload(id) => self.transition_download(id, DownloadState::Paused),
            UiMessage::ResumeDownload(id) => self.transition_download(id, DownloadState::Queued),
            UiMessage::CancelDownload(id) => self.transition_download(id, DownloadState::Cancelled),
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
        self.hub.search_loading = true;
        self.hub.initial_search_requested = true;
        let query = self.hub.current_query();
        self.dispatch(CoordinatorCommand::Core(AppCommand::SearchHub { query }));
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
        self.hub.download_drawer_open = true;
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
                    self.hub.search_loading = false;
                }
            }
            CoordinatorEvent::HubModelDetailsLoaded(details) => {
                let preferred = pick_default_quant(&details.quant_options);
                self.hub.selected_repo_id = Some(details.summary.repo_id.clone());
                self.hub.selected_quant_label = preferred;
                self.hub.readme_markdown = (!details.readme_markdown.trim().is_empty())
                    .then(|| markdown::Content::parse(&details.readme_markdown));
                self.hub.selected_details = Some(*details);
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

fn upsert_local_download(downloads: &mut Vec<DownloadJob>, job: DownloadJob) {
    if let Some(existing) = downloads.iter_mut().find(|j| j.id == job.id) {
        *existing = job;
    } else {
        downloads.insert(0, job);
    }
}

fn pick_default_quant(options: &[QuantOption]) -> Option<String> {
    options
        .iter()
        .find(|q| q.quant_label == "Q4_K_M")
        .or_else(|| {
            options
                .iter()
                .find(|q| matches!(q.fit_verdict, FitVerdict::FitsInVram))
        })
        .or_else(|| options.first())
        .map(|q| q.quant_label.clone())
}

fn estimate_summary_q4_bytes(summary: &HubModelSummary) -> Option<u64> {
    let label = summary.parameter_label.as_deref()?;
    let upper = label.trim().to_ascii_uppercase();
    let (num_str, multiplier) = if let Some(b) = upper.strip_suffix('B') {
        (b, 1_000_000_000.0_f64)
    } else {
        let m = upper.strip_suffix('M')?;
        (m, 1_000_000.0_f64)
    };
    let count = if let Some((a, b)) = num_str.split_once('X') {
        a.parse::<f64>().ok()? * b.parse::<f64>().ok()?
    } else {
        num_str.parse::<f64>().ok()?
    };
    let approx_q4_bytes = (count * multiplier * 0.6).round().max(1.0) as u64;
    Some(approx_q4_bytes)
}
