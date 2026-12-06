use std::collections::HashSet;

use iced::widget::markdown;
use yali_core::{
    DownloadJob, DownloadState, FitVerdict, HardwareProfile, HubModelDetails, HubModelSummary,
    HubSearchQuery, HubSortOrder, ModelCapability, QuantOption,
};
use yali_hub::{estimate_summary_q4_bytes, recommend_models_for_hardware};

use crate::message::LibraryTab;

const HUB_SEARCH_LIMIT: u32 = 36;
pub const COLLAPSED_RECOMMENDATION_COUNT: usize = 3;

#[derive(Debug, Default)]
pub struct HubState {
    pub search_query: String,
    pub search_revision: u64,
    pub sort_order: HubSortOrder,
    pub fits_device_only: bool,
    pub capability_filter: Option<ModelCapability>,
    pub results: Vec<HubModelSummary>,
    pub recommendations_expanded: bool,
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
            .filter(|summary| self.matches_local_filters(summary, hardware))
            .collect()
    }

    pub fn grouped_browse_results(
        &self,
        hardware: Option<&HardwareProfile>,
    ) -> (Vec<&HubModelSummary>, usize, Vec<&HubModelSummary>) {
        let filtered: Vec<HubModelSummary> = self
            .visible_results(hardware)
            .into_iter()
            .cloned()
            .collect();
        let ranked_ids: Vec<String> = recommend_models_for_hardware(&filtered, hardware)
            .into_iter()
            .map(|s| s.repo_id.clone())
            .collect();
        let total_rec = ranked_ids.len();
        let limit = if self.recommendations_expanded {
            total_rec
        } else {
            total_rec.min(COLLAPSED_RECOMMENDATION_COUNT)
        };
        let shown_ids: HashSet<&str> = ranked_ids.iter().take(limit).map(String::as_str).collect();
        let recommended = ranked_ids
            .iter()
            .take(limit)
            .filter_map(|id| self.results.iter().find(|s| &s.repo_id == id))
            .collect();
        let rest = self
            .visible_results(hardware)
            .into_iter()
            .filter(|s| !shown_ids.contains(s.repo_id.as_str()))
            .collect();
        (recommended, total_rec, rest)
    }

    fn matches_local_filters(
        &self,
        summary: &HubModelSummary,
        hardware: Option<&HardwareProfile>,
    ) -> bool {
        if self
            .capability_filter
            .is_some_and(|cap| !summary.capabilities.contains(&cap))
        {
            return false;
        }
        match (
            self.fits_device_only,
            hardware,
            estimate_summary_q4_bytes(summary),
        ) {
            (true, Some(hw), Some(bytes)) => FitVerdict::evaluate(hw, bytes, None).fits_on_device(),
            _ => true,
        }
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

    pub fn active_or_paused_download_for(
        &self,
        repo_id: &str,
        option: &QuantOption,
    ) -> Option<&DownloadJob> {
        let candidate_files = option.all_files();
        self.downloads.iter().find(|job| {
            !job.state.is_terminal()
                && job.repo_id == repo_id
                && (job.quant_label == option.quant_label
                    || job.files.iter().any(|existing| {
                        candidate_files
                            .iter()
                            .any(|cand| cand.filename == existing.filename)
                    }))
        })
    }

    pub fn clear_completed_download_for_model(
        &mut self,
        model_id: &str,
        model_location: Option<&str>,
    ) {
        self.downloads.retain(|job| {
            if job.state != DownloadState::Completed {
                return true;
            }
            if format!("{}:{}", job.repo_id, job.quant_label) == model_id {
                return false;
            }
            if let Some(loc) = model_location {
                let matches_file = job.files.iter().any(|file| {
                    let mut path = job.target_dir.clone();
                    for seg in file.filename.split('/') {
                        path.push(seg);
                    }
                    path.to_string_lossy() == loc
                });
                if matches_file {
                    return false;
                }
            }
            true
        });
    }

    pub fn selected_quant(&self) -> Option<&QuantOption> {
        let details = self.selected_details.as_ref()?;
        self.selected_quant_label
            .as_deref()
            .and_then(|label| {
                details
                    .quant_options
                    .iter()
                    .find(|q| q.quant_label == label)
            })
            .or_else(|| details.quant_options.first())
    }
}
