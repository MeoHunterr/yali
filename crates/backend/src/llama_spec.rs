use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::OwnedRwLockReadGuard;
use yali_core::{CoreError, KvCacheQuant, MAX_CONTEXT_LENGTH, OffloadPlan};

use crate::llama_child::RunningInstance;

pub struct UpstreamLease {
    pub base_url: String,
    pub api_key: Option<String>,
    _guard: Option<OwnedRwLockReadGuard<Option<RunningInstance>>>,
}

impl fmt::Debug for UpstreamLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpstreamLease")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("managed", &self._guard.is_some())
            .finish()
    }
}

impl UpstreamLease {
    pub fn unmanaged(base_url: String) -> Self {
        Self {
            base_url,
            api_key: None,
            _guard: None,
        }
    }

    pub(crate) fn managed(
        base_url: String,
        api_key: String,
        guard: OwnedRwLockReadGuard<Option<RunningInstance>>,
    ) -> Self {
        Self {
            base_url,
            api_key: Some(api_key),
            _guard: Some(guard),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlamaServerConfig {
    pub binary_path: PathBuf,
    pub startup_timeout: Duration,
    pub health_poll_interval: Duration,
    pub shutdown_timeout: Duration,
    pub extra_args: Vec<String>,
}

impl Default for LlamaServerConfig {
    fn default() -> Self {
        Self {
            binary_path: PathBuf::from("llama-server"),
            startup_timeout: Duration::from_secs(60),
            health_poll_interval: Duration::from_millis(100),
            shutdown_timeout: Duration::from_secs(5),
            extra_args: Vec::new(),
        }
    }
}

const fn default_flash_attention() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramSaverConfig {
    pub flash_attention: bool,
    pub kv_cache_quant: KvCacheQuant,
}

impl Default for VramSaverConfig {
    fn default() -> Self {
        Self {
            flash_attention: default_flash_attention(),
            kv_cache_quant: KvCacheQuant::F16,
        }
    }
}

impl VramSaverConfig {
    pub const fn new(flash_attention: bool, kv_cache_quant: KvCacheQuant) -> Self {
        Self {
            flash_attention: flash_attention || kv_cache_quant.requires_flash_attention(),
            kv_cache_quant,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlamaLaunchSpec {
    pub model_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    #[serde(default = "default_flash_attention")]
    pub flash_attention: bool,
    #[serde(default)]
    pub kv_cache_quant: KvCacheQuant,
}

impl LlamaLaunchSpec {
    pub fn new(
        model_path: impl Into<PathBuf>,
        ctx_size: u32,
        offload_plan: Option<OffloadPlan>,
    ) -> Result<Self, CoreError> {
        if ctx_size == 0 || ctx_size > MAX_CONTEXT_LENGTH {
            return Err(CoreError::Validation(format!(
                "ctx_size must be within 1..={MAX_CONTEXT_LENGTH}"
            )));
        }
        let model_path = model_path.into();
        if !has_gguf_extension(&model_path) {
            return Err(CoreError::Validation(format!(
                "local model path must point to a .gguf file: {}",
                model_path.display()
            )));
        }
        let n_gpu_layers = match offload_plan {
            Some(plan) => {
                plan.validate()?;
                if plan.fits_entirely_in_vram {
                    999
                } else {
                    plan.n_gpu_layers
                }
            }
            None => 0,
        };
        Ok(Self {
            model_path,
            mmproj_path: None,
            ctx_size,
            n_gpu_layers,
            flash_attention: default_flash_attention(),
            kv_cache_quant: KvCacheQuant::F16,
        })
    }

    pub const fn with_vram_saver(
        mut self,
        flash_attention: bool,
        kv_cache_quant: KvCacheQuant,
    ) -> Self {
        self.flash_attention = flash_attention || kv_cache_quant.requires_flash_attention();
        self.kv_cache_quant = kv_cache_quant;
        self
    }

    pub const fn effective_flash_attention(&self) -> bool {
        self.flash_attention || self.kv_cache_quant.requires_flash_attention()
    }

    pub fn with_mmproj(
        mut self,
        mmproj_path: Option<impl Into<PathBuf>>,
    ) -> Result<Self, CoreError> {
        let Some(raw) = mmproj_path else {
            self.mmproj_path = None;
            return Ok(self);
        };
        let path = raw.into();
        if !has_gguf_extension(&path) {
            return Err(CoreError::Validation(format!(
                "mmproj path must point to a .gguf file: {}",
                path.display()
            )));
        }
        self.mmproj_path = Some(path);
        Ok(self)
    }

    pub fn with_mmproj_if_enabled(
        mut self,
        mmproj_path: Option<impl Into<PathBuf>>,
        vision_enabled: bool,
    ) -> Result<Self, CoreError> {
        if !vision_enabled {
            self.mmproj_path = None;
            return Ok(self);
        }
        self.with_mmproj(mmproj_path)
    }
}

fn has_gguf_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
}
