use std::collections::HashSet;

use iced::widget::markdown;
use yali_core::{
    DownloadJob, DownloadState, FitVerdict, HardwareProfile, HubModelDetails, HubModelSummary,
    HubSearchQuery, HubSortOrder, ModelCapability, QuantOption,
};
use yali_hub::{
    ModelFamily, RecommendedQuant, effective_rotation_seed, estimate_summary_q4_bytes,
    infer_model_family, recommend_models_for_hardware_with_seed, recommend_quant_for_hardware,
};

use crate::message::LibraryTab;

const HUB_SEARCH_LIMIT: u32 = 48;
pub const COLLAPSED_RECOMMENDATION_COUNT: usize = 3;

#[derive(Debug, Default)]
pub struct HubResultCache {
    pub visible_indices: Vec<usize>,
    pub recommended_indices: Vec<usize>,
    pub browse_rest_indices: Vec<usize>,
    pub total_recommended: usize,
    pub verified_indices: Vec<usize>,
    pub community_indices: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct HubState {
    pub search_query: String,
    pub search_revision: u64,
    pub sort_order: HubSortOrder,
    pub fits_device_only: bool,
    pub capability_filter: Option<ModelCapability>,
    pub family_filter: Option<ModelFamily>,
    pub refresh_seed: u32,
    pub results: Vec<HubModelSummary>,
    pub result_cache: HubResultCache,
    pub recommendations_expanded: bool,
    pub search_loading: bool,
    pub initial_search_requested: bool,
    pub selected_repo_id: Option<String>,
    pub selected_details: Option<HubModelDetails>,
    pub selected_quant_label: Option<String>,
    pub recommended_quant: Option<RecommendedQuant>,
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

    pub fn rebuild_result_cache(&mut self, hardware: Option<&HardwareProfile>) {
        let visible_indices: Vec<usize> = self
            .results
            .iter()
            .enumerate()
            .filter(|(_, summary)| self.matches_local_filters(summary, hardware))
            .map(|(idx, _)| idx)
            .collect();

        let filtered: Vec<HubModelSummary> = visible_indices
            .iter()
            .map(|&idx| self.results[idx].clone())
            .collect();
        let seed = effective_rotation_seed(self.refresh_seed);
        let ranked_ids: Vec<String> =
            recommend_models_for_hardware_with_seed(&filtered, hardware, seed)
                .into_iter()
                .map(|s| s.repo_id.clone())
                .collect();
        let total_recommended = ranked_ids.len();
        let limit = if self.recommendations_expanded {
            total_recommended
        } else {
            total_recommended.min(COLLAPSED_RECOMMENDATION_COUNT)
        };
        let shown_ids: HashSet<&str> = ranked_ids.iter().take(limit).map(String::as_str).collect();
        let recommended_indices: Vec<usize> = ranked_ids
            .iter()
            .take(limit)
            .filter_map(|id| self.results.iter().position(|s| &s.repo_id == id))
            .collect();
        let browse_rest_indices: Vec<usize> = visible_indices
            .iter()
            .copied()
            .filter(|&idx| !shown_ids.contains(self.results[idx].repo_id.as_str()))
            .collect();

        let mut verified_indices = Vec::new();
        let mut community_indices = Vec::new();
        for &idx in &visible_indices {
            if self.results[idx].is_verified {
                verified_indices.push(idx);
            } else {
                community_indices.push(idx);
            }
        }

        self.result_cache = HubResultCache {
            visible_indices,
            recommended_indices,
            browse_rest_indices,
            total_recommended,
            verified_indices,
            community_indices,
        };
        self.refresh_recommended_quant(hardware);
    }

    pub fn refresh_recommended_quant(&mut self, hardware: Option<&HardwareProfile>) {
        self.recommended_quant = self
            .selected_details
            .as_ref()
            .and_then(|d| recommend_quant_for_hardware(&d.quant_options, hardware));
    }

    pub fn cached_visible_results(&self) -> Vec<&HubModelSummary> {
        self.result_cache
            .visible_indices
            .iter()
            .filter_map(|&idx| self.results.get(idx))
            .collect()
    }

    pub fn cached_grouped_browse_results(
        &self,
    ) -> (Vec<&HubModelSummary>, usize, Vec<&HubModelSummary>) {
        let recommended = self
            .result_cache
            .recommended_indices
            .iter()
            .filter_map(|&idx| self.results.get(idx))
            .collect();
        let rest = self
            .result_cache
            .browse_rest_indices
            .iter()
            .filter_map(|&idx| self.results.get(idx))
            .collect();
        (recommended, self.result_cache.total_recommended, rest)
    }

    pub fn cached_query_sections(&self) -> (Vec<&HubModelSummary>, Vec<&HubModelSummary>) {
        let verified = self
            .result_cache
            .verified_indices
            .iter()
            .filter_map(|&idx| self.results.get(idx))
            .collect();
        let community = self
            .result_cache
            .community_indices
            .iter()
            .filter_map(|&idx| self.results.get(idx))
            .collect();
        (verified, community)
    }

    pub fn visible_results(&self, _hardware: Option<&HardwareProfile>) -> Vec<&HubModelSummary> {
        self.cached_visible_results()
    }

    pub fn grouped_browse_results(
        &self,
        _hardware: Option<&HardwareProfile>,
    ) -> (Vec<&HubModelSummary>, usize, Vec<&HubModelSummary>) {
        self.cached_grouped_browse_results()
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
        if self
            .family_filter
            .is_some_and(|fam| infer_model_family(summary) != fam)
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
