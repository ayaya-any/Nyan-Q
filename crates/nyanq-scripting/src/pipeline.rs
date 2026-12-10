use crate::engine::{ExecutionControl, ScriptEngine};
use crate::types::{
    MAX_CONFIG_BYTES, PipelineResult, ScriptExecutionLimits, ScriptRunStatus, ScriptStep,
    StepOutcome,
};
use nyanq_core::formatters::write_file_atomic;
use nyanq_core::runtime_config::RuntimeConfig;
use nyanq_core::types::AppSettings;
use nyanq_core::yaml_doc::{DiffResult, YamlDocument, YamlNode, diff_yaml};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct PipelineRequest {
    pub raw_yaml: String,
    pub profile_name: String,
    pub settings: AppSettings,
    pub steps: Vec<ScriptStep>,
    pub limits: ScriptExecutionLimits,
    pub stop_on_error: bool,
    pub apply_client_settings: bool,
    pub compute_diff: bool,
}

pub struct ScriptPipeline;

impl ScriptPipeline {
    /// Runs the full script pipeline on a dedicated thread with an 8 MiB stack so deep recursion is safe.
    pub fn run_on_worker_thread(
        request: PipelineRequest,
        control: Option<ExecutionControl>,
    ) -> PipelineResult {
        let handle = std::thread::Builder::new()
            .name("nyanq-script-pipeline".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || Self::process(&request, control.as_ref()));

        match handle {
            Ok(h) => match h.join() {
                Ok(res) => res,
                Err(_) => PipelineResult {
                    ok: false,
                    partial: false,
                    baseline_yaml: String::new(),
                    final_yaml: String::new(),
                    warnings: Vec::new(),
                    steps: Vec::new(),
                    diff: DiffResult::default(),
                    error: "脚本执行线程发生异常中断".to_string(),
                    error_stack: String::new(),
                    failing_script_id: None,
                    failing_script_name: None,
                    failing_version_sha256: None,
                    elapsed_ms: 0,
                },
            },
            Err(e) => PipelineResult {
                ok: false,
                partial: false,
                baseline_yaml: String::new(),
                final_yaml: String::new(),
                warnings: Vec::new(),
                steps: Vec::new(),
                diff: DiffResult::default(),
                error: format!("无法启动脚本工作线程：{e}"),
                error_stack: String::new(),
                failing_script_id: None,
                failing_script_name: None,
                failing_version_sha256: None,
                elapsed_ms: 0,
            },
        }
    }

    pub fn process(
        request: &PipelineRequest,
        control: Option<&ExecutionControl>,
    ) -> PipelineResult {
        let started = Instant::now();
        let mut warnings = Vec::new();
        let mut step_outcomes = Vec::new();
        let mut partial = false;

        let baseline_yaml = if request.apply_client_settings {
            match RuntimeConfig::build(&request.raw_yaml, &request.settings) {
                Ok(built) => {
                    warnings.extend(built.warnings);
                    built.yaml
                }
                Err(e) => {
                    return failed_pipeline(
                        started,
                        String::new(),
                        warnings,
                        step_outcomes,
                        e,
                        String::new(),
                        None,
                        None,
                        None,
                    );
                }
            }
        } else {
            request.raw_yaml.clone()
        };

        let baseline_doc = match YamlDocument::parse(&baseline_yaml) {
            Ok(doc) => doc,
            Err(e) => {
                return failed_pipeline(
                    started,
                    baseline_yaml,
                    warnings,
                    step_outcomes,
                    e,
                    String::new(),
                    None,
                    None,
                    None,
                );
            }
        };
        if !baseline_doc.root.is_mapping() {
            return failed_pipeline(
                started,
                baseline_yaml,
                warnings,
                step_outcomes,
                "配置文件根节点必须为 YAML 映射".to_string(),
                String::new(),
                None,
                None,
                None,
            );
        }

        let mut current = baseline_doc.root.clone();

        for step in &request.steps {
            if control.is_some_and(ExecutionControl::is_canceled) {
                return failed_pipeline(
                    started,
                    baseline_yaml,
                    warnings,
                    step_outcomes,
                    "脚本执行已取消".to_string(),
                    String::new(),
                    Some(step.id.clone()),
                    Some(step.name.clone()),
                    Some(step.sha256.clone()),
                );
            }

            if let Some(ref integrity_err) = step.integrity_error {
                let err_msg = format!("完整性校验失败（{}）：{integrity_err}", step.name);
                step_outcomes.push(StepOutcome {
                    script_id: step.id.clone(),
                    script_name: step.name.clone(),
                    status: ScriptRunStatus::Failed,
                    skipped: !request.stop_on_error,
                    logs: Vec::new(),
                    error: err_msg.clone(),
                    stack: String::new(),
                    elapsed_ms: 0,
                });
                if request.stop_on_error {
                    return failed_pipeline(
                        started,
                        baseline_yaml,
                        warnings,
                        step_outcomes,
                        err_msg,
                        String::new(),
                        Some(step.id.clone()),
                        Some(step.name.clone()),
                        Some(step.sha256.clone()),
                    );
                }
                partial = true;
                continue;
            }

            let run = ScriptEngine::execute(
                &step.name,
                &step.source,
                &current,
                &request.profile_name,
                &request.limits,
                false,
                control,
            );

            if run.status == ScriptRunStatus::Success
                && let Some(next_cfg) = run.config
            {
                current = next_cfg;
                step_outcomes.push(StepOutcome {
                    script_id: step.id.clone(),
                    script_name: step.name.clone(),
                    status: ScriptRunStatus::Success,
                    skipped: false,
                    logs: run.logs,
                    error: String::new(),
                    stack: String::new(),
                    elapsed_ms: run.elapsed_ms,
                });
                continue;
            }

            let err_msg = format!(
                "脚本“{}”执行失败（{}）：{}",
                step.name, run.error_name, run.error_message
            );
            let is_canceled = run.status == ScriptRunStatus::Canceled;
            step_outcomes.push(StepOutcome {
                script_id: step.id.clone(),
                script_name: step.name.clone(),
                status: run.status,
                skipped: !request.stop_on_error && !is_canceled,
                logs: run.logs,
                error: err_msg.clone(),
                stack: run.error_stack.clone(),
                elapsed_ms: run.elapsed_ms,
            });

            if request.stop_on_error || is_canceled {
                return failed_pipeline(
                    started,
                    baseline_yaml,
                    warnings,
                    step_outcomes,
                    err_msg,
                    run.error_stack,
                    Some(step.id.clone()),
                    Some(step.name.clone()),
                    Some(step.sha256.clone()),
                );
            }
            partial = true;
        }

        let dumped = YamlDocument { root: current }.dump(2);
        let final_yaml = if request.apply_client_settings {
            match RuntimeConfig::build(&dumped, &request.settings) {
                Ok(built) => {
                    warnings = built.warnings;
                    built.yaml
                }
                Err(e) => {
                    return failed_pipeline(
                        started,
                        baseline_yaml,
                        warnings,
                        step_outcomes,
                        e,
                        String::new(),
                        None,
                        None,
                        None,
                    );
                }
            }
        } else {
            dumped
        };

        if final_yaml.len() > MAX_CONFIG_BYTES {
            return failed_pipeline(
                started,
                baseline_yaml,
                warnings,
                step_outcomes,
                "脚本生成的最终 YAML 配置超过 64 MB 限制".to_string(),
                String::new(),
                None,
                None,
                None,
            );
        }

        let final_doc = match YamlDocument::parse(&final_yaml) {
            Ok(doc) => doc,
            Err(e) => {
                return failed_pipeline(
                    started,
                    baseline_yaml,
                    warnings,
                    step_outcomes,
                    format!("最终配置 YAML 复解析失败：{e}"),
                    String::new(),
                    None,
                    None,
                    None,
                );
            }
        };

        if let Err(schema_err) = validate_top_level_schema(&final_doc.root) {
            return failed_pipeline(
                started,
                baseline_yaml,
                warnings,
                step_outcomes,
                schema_err,
                String::new(),
                None,
                None,
                None,
            );
        }

        let diff = if request.compute_diff {
            diff_yaml(&baseline_doc.root, &final_doc.root, 1000)
        } else {
            DiffResult::default()
        };

        PipelineResult {
            ok: true,
            partial,
            baseline_yaml,
            final_yaml,
            warnings,
            steps: step_outcomes,
            diff,
            error: String::new(),
            error_stack: String::new(),
            failing_script_id: None,
            failing_script_name: None,
            failing_version_sha256: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn failed_pipeline(
    started: Instant,
    baseline_yaml: String,
    warnings: Vec<String>,
    steps: Vec<StepOutcome>,
    error: String,
    error_stack: String,
    failing_script_id: Option<String>,
    failing_script_name: Option<String>,
    failing_version_sha256: Option<String>,
) -> PipelineResult {
    PipelineResult {
        ok: false,
        partial: false,
        baseline_yaml,
        final_yaml: String::new(),
        warnings,
        steps,
        diff: DiffResult::default(),
        error,
        error_stack,
        failing_script_id,
        failing_script_name,
        failing_version_sha256,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

pub fn validate_top_level_schema(root: &YamlNode) -> Result<(), String> {
    if !root.is_mapping() {
        return Err("最终配置根节点必须为映射对象".to_string());
    }
    for seq_key in ["proxies", "proxy-groups", "rules"] {
        if let Some(node) = root.get(seq_key)
            && !node.is_null()
        {
            let Some(items) = node.as_sequence() else {
                return Err(format!("配置顶层字段 `{seq_key}` 必须为列表"));
            };
            if seq_key == "rules" {
                for (i, item) in items.iter().enumerate() {
                    if !item.is_scalar() || item.is_null() {
                        return Err(format!("rules[{i}] 必须为字符串标量"));
                    }
                }
            } else {
                for (i, item) in items.iter().enumerate() {
                    if !item.is_mapping() {
                        return Err(format!("{seq_key}[{i}] 必须为映射对象"));
                    }
                }
            }
        }
    }
    for map_key in [
        "dns",
        "rule-providers",
        "proxy-providers",
        "hosts",
        "tun",
        "profile",
    ] {
        if let Some(node) = root.get(map_key)
            && !node.is_null()
            && !node.is_mapping()
        {
            return Err(format!("配置顶层字段 `{map_key}` 必须为映射对象"));
        }
    }
    Ok(())
}

/// Runs `<corePath> -t -d <dataDir> -f <configPath>` with a bounded timeout.
pub struct MihomoConfigValidator;

impl MihomoConfigValidator {
    pub fn validate(
        core_path: &Path,
        config_path: &Path,
        data_dir: &Path,
        timeout_ms: u64,
    ) -> Result<(), String> {
        let timeout = Duration::from_millis(timeout_ms.clamp(3_000, 120_000));
        let mut cmd = Command::new(core_path);
        cmd.arg("-t")
            .arg("-d")
            .arg(data_dir)
            .arg("-f")
            .arg(config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 Mihomo 配置校验（{}）：{e}", core_path.display()))?;

        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!(
                            "Mihomo 配置校验超时（超过 {} 秒）",
                            timeout.as_secs()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                Err(e) => return Err(format!("等待 Mihomo 配置校验失败：{e}")),
            }
        }

        let out = child
            .wait_with_output()
            .map_err(|e| format!("读取 Mihomo 校验输出失败：{e}"))?;

        if out.status.success() {
            return Ok(());
        }

        let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.stderr.is_empty() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(&String::from_utf8_lossy(&out.stderr));
        }
        let trimmed = combined.trim();
        if trimmed.is_empty() {
            let code = out.status.code().unwrap_or(-1);
            return Err(format!("Mihomo 以退出码 {code} 拒绝了配置"));
        }
        let tail = if trimmed.chars().count() > 4000 {
            let skip = trimmed.chars().count() - 4000;
            let suffix: String = trimmed.chars().skip(skip).collect();
            format!("…{suffix}")
        } else {
            trimmed.to_string()
        };
        Err(format!("Mihomo 配置检测失败：{tail}"))
    }
}

/// Composes runtime config through `ScriptPipeline`, validates via `mihomo -t` on candidate file,
/// and atomically commits to `runtime/config.yaml` only after passing validation.
pub struct ConfigComposer;

impl ConfigComposer {
    pub fn compose_validated(
        request: PipelineRequest,
        candidate_dir: &Path,
        validate_core: Option<(&Path, &Path, u64)>,
        control: Option<ExecutionControl>,
    ) -> PipelineResult {
        let mut result = ScriptPipeline::run_on_worker_thread(request, control);
        if !result.ok {
            return result;
        }
        if let Some((core_path, data_dir, timeout_ms)) = validate_core {
            let validated = (|| {
                std::fs::create_dir_all(candidate_dir).map_err(|e| e.to_string())?;
                let mut candidate = tempfile::Builder::new()
                    .prefix("config-candidate-")
                    .suffix(".yaml")
                    .tempfile_in(candidate_dir)
                    .map_err(|e| format!("创建候选运行时配置失败：{e}"))?;
                candidate
                    .write_all(result.final_yaml.as_bytes())
                    .map_err(|e| format!("写入候选运行时配置失败：{e}"))?;
                let candidate = candidate.into_temp_path();
                MihomoConfigValidator::validate(core_path, &candidate, data_dir, timeout_ms)
            })();
            if let Err(error) = validated {
                result.ok = false;
                result.error = error;
            }
        }
        result
    }

    pub fn compose_and_commit(
        request: PipelineRequest,
        candidate_path: &Path,
        target_path: &Path,
        validate_core: Option<(&Path, &Path, u64)>,
        control: Option<ExecutionControl>,
    ) -> PipelineResult {
        let candidate_dir = candidate_path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut result = Self::compose_validated(request, candidate_dir, validate_core, control);
        if result.ok
            && let Err(e) = write_file_atomic(target_path, result.final_yaml.as_bytes())
        {
            result.ok = false;
            result.error = format!("提交运行时配置失败：{e}");
        }
        result
    }
}
