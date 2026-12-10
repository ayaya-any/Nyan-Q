use crate::types::{
    ConsoleLogLine, MAX_SCRIPT_SIZE, ScriptExecutionLimits, ScriptLogLevel, ScriptRunResult,
    ScriptRunStatus,
};
use nyanq_core::yaml_doc::{DiffResult, ScalarType, YamlNode, diff_yaml};
use regex::Regex;
use rquickjs::prelude::Rest;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Filter, Function, Object, Runtime, Type, Value, qjs,
};
use std::collections::HashSet;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_STACK_BYTES: usize = 512 * 1024;
const MAX_RETURN_DEPTH: usize = 128;
const MAX_CONVERTED_NODES: usize = 200_000;
const NODE_OVERHEAD_BYTES: usize = 16;
const MAX_CONSOLE_BYTES: usize = 1024 * 1024;
const MAX_ARG_CHARS: usize = 8192;
const MAX_LINE_CHARS: usize = 16384;

#[derive(Debug, Clone)]
pub struct SyntaxDiagnostic {
    pub name: String,
    pub message: String,
    pub line: usize,   // 0-based
    pub column: usize, // 0-based
}

#[derive(Debug, Clone, Default)]
pub struct ExecutionControl {
    cancel_requested: Arc<AtomicBool>,
}

impl ExecutionControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
    }

    pub fn is_canceled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }
}

pub struct ScriptEngine;

impl ScriptEngine {
    /// Compile-only syntax validation in an isolated QuickJS context (never executes code).
    pub fn validate_syntax(source: &str) -> Result<(), SyntaxDiagnostic> {
        if source.len() > MAX_SCRIPT_SIZE * 2 {
            return Err(SyntaxDiagnostic {
                name: "RangeError".to_string(),
                message: "脚本体积超过限制".to_string(),
                line: 0,
                column: 0,
            });
        }
        let rt = Runtime::new().map_err(|e| SyntaxDiagnostic {
            name: "RuntimeError".to_string(),
            message: format!("无法初始化 QuickJS：{e}"),
            line: 0,
            column: 0,
        })?;
        rt.set_memory_limit(64 * 1024 * 1024);
        rt.set_max_stack_size(MAX_STACK_BYTES);
        let deadline = Instant::now() + Duration::from_secs(2);
        rt.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));

        let ctx = Context::full(&rt).map_err(|e| SyntaxDiagnostic {
            name: "RuntimeError".to_string(),
            message: format!("无法创建 QuickJS 上下文：{e}"),
            line: 0,
            column: 0,
        })?;

        ctx.with(|ctx| compile_only_check(&ctx, source))
    }

    /// Executes `main(config, profileName)` inside a fresh isolated QuickJS runtime/context.
    pub fn execute(
        script_name: &str,
        source: &str,
        config: &YamlNode,
        profile_name: &str,
        limits: &ScriptExecutionLimits,
        compute_diff: bool,
        control: Option<&ExecutionControl>,
    ) -> ScriptRunResult {
        let started = Instant::now();
        let make_err = |status: ScriptRunStatus,
                        name: &str,
                        msg: String,
                        stack: String,
                        logs: Vec<ConsoleLogLine>| {
            let (line, col) = extract_line_col(&stack)
                .or_else(|| extract_line_col(&msg))
                .unzip();
            ScriptRunResult {
                status,
                config: None,
                logs,
                diff: DiffResult::default(),
                error_name: name.to_string(),
                error_message: msg,
                error_stack: stack,
                error_line: line,
                error_column: col,
                elapsed_ms: started.elapsed().as_millis() as u64,
            }
        };

        if source.trim().is_empty() {
            return make_err(
                ScriptRunStatus::Failed,
                "SyntaxError",
                "脚本内容为空".to_string(),
                String::new(),
                Vec::new(),
            );
        }
        if source.len() > MAX_SCRIPT_SIZE * 2 {
            return make_err(
                ScriptRunStatus::Failed,
                "RangeError",
                "脚本大小超过 512 KiB 限制".to_string(),
                String::new(),
                Vec::new(),
            );
        }

        let timeout_ms = limits.timeout_ms.clamp(100, 120_000);
        let memory_limit = limits
            .memory_limit_bytes
            .clamp(8 * 1024 * 1024, 2048 * 1024 * 1024);
        let max_config_bytes = if limits.max_config_bytes > 0 {
            limits.max_config_bytes
        } else {
            8 * 1024 * 1024
        };
        let max_log_entries = limits.max_log_entries.clamp(100, 10_000);

        let rt = match Runtime::new() {
            Ok(r) => r,
            Err(e) => {
                return make_err(
                    ScriptRunStatus::Failed,
                    "RuntimeError",
                    format!("无法创建 QuickJS 运行时：{e}"),
                    String::new(),
                    Vec::new(),
                );
            }
        };
        rt.set_memory_limit(memory_limit);
        rt.set_max_stack_size(MAX_STACK_BYTES);

        let cancel_flag = control
            .map(|c| c.cancel_requested.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let timed_out = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);

        {
            let cancel_c = cancel_flag.clone();
            let timed_out_c = timed_out.clone();
            rt.set_interrupt_handler(Some(Box::new(move || {
                if cancel_c.load(Ordering::SeqCst) {
                    return true;
                }
                if Instant::now() >= deadline {
                    timed_out_c.store(true, Ordering::SeqCst);
                    return true;
                }
                false
            })));
        }

        let ctx = match Context::full(&rt) {
            Ok(c) => c,
            Err(e) => {
                return make_err(
                    ScriptRunStatus::Failed,
                    "RuntimeError",
                    format!("无法创建 QuickJS 上下文：{e}"),
                    String::new(),
                    Vec::new(),
                );
            }
        };

        let log_state = Arc::new(Mutex::new(ConsoleBuffer {
            lines: Vec::new(),
            total_bytes: 0,
            max_entries: max_log_entries,
            truncated_notified: false,
        }));

        let safe_name: String = script_name
            .chars()
            .map(|c| if c.is_control() || c == '\0' { '_' } else { c })
            .take(64)
            .collect();
        let file_label = format!("<script:{safe_name}>");

        let exec_outcome = ctx.with(
            |ctx| -> Result<YamlNode, (ScriptRunStatus, String, String, String)> {
                // Disable blocking & module loading on raw runtime
                unsafe {
                    let raw_rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
                    qjs::JS_SetCanBlock(raw_rt, false);
                    qjs::JS_SetModuleLoaderFunc(
                        raw_rt,
                        None,
                        Some(reject_module_loader),
                        std::ptr::null_mut(),
                    );
                }

                // Inject safe `console`
                if let Err(e) = install_console(&ctx, log_state.clone()) {
                    return Err((
                        ScriptRunStatus::Failed,
                        "RuntimeError".to_string(),
                        format!("初始化 console 失败：{e}"),
                        String::new(),
                    ));
                }

                // Evaluate script globally
                let eval_res = eval_global_with_filename(&ctx, source, &file_label);
                if let Err(caught) = eval_res {
                    return Err(classify_error(caught, &cancel_flag, &timed_out, false));
                }

                // Look up `main`
                let main_val: Value = match ctx.eval::<Value, _>("main").catch(&ctx) {
                    Ok(v) => v,
                    Err(_) => {
                        return Err((
                            ScriptRunStatus::Failed,
                            "TypeError".to_string(),
                            "脚本未定义 main(config, profileName) 入口函数".to_string(),
                            String::new(),
                        ));
                    }
                };
                let Some(main_fn) = main_val.as_function() else {
                    return Err((
                        ScriptRunStatus::Failed,
                        "TypeError".to_string(),
                        "main 必须是一个函数：function main(config, profileName)".to_string(),
                        String::new(),
                    ));
                };

                // Convert YAML config -> JS value
                let js_config = match yaml_to_js(&ctx, config, 0) {
                    Ok(v) => v,
                    Err(msg) => {
                        return Err((
                            ScriptRunStatus::Failed,
                            "RangeError".to_string(),
                            msg,
                            String::new(),
                        ));
                    }
                };

                // Call main(config, profileName)
                let ret_val: Value = match main_fn
                    .call::<_, Value>((js_config, profile_name))
                    .catch(&ctx)
                {
                    Ok(v) => v,
                    Err(caught) => {
                        return Err(classify_error(caught, &cancel_flag, &timed_out, false));
                    }
                };

                // Resolve Promise if async main
                let resolved_val = if let Some(promise) = ret_val.as_promise() {
                    resolve_promise_sync(&rt, &ctx, promise, &cancel_flag, &timed_out, deadline)?
                } else {
                    ret_val
                };

                // Convert JS return value -> YamlNode with strict whitelist & bomb limits
                let mut conv_ctx = ConvertCtx {
                    nodes: 0,
                    bytes: 0,
                    max_bytes: max_config_bytes,
                    ancestors: HashSet::new(),
                    cancel: &cancel_flag,
                    timed_out: &timed_out,
                    deadline,
                };
                match js_to_yaml_root(&ctx, &resolved_val, &mut conv_ctx) {
                    Ok(node) => Ok(node),
                    Err(ConvertError::Canceled) => Err((
                        ScriptRunStatus::Canceled,
                        "CancelError".to_string(),
                        "脚本执行已取消".to_string(),
                        String::new(),
                    )),
                    Err(ConvertError::TimedOut) => Err((
                        ScriptRunStatus::TimedOut,
                        "TimeoutError".to_string(),
                        format!("脚本执行超过 {timeout_ms} ms 限制"),
                        String::new(),
                    )),
                    Err(ConvertError::LimitExceeded(msg)) => Err((
                        ScriptRunStatus::MemoryExceeded,
                        "RangeError".to_string(),
                        msg,
                        String::new(),
                    )),
                    Err(ConvertError::InvalidValue(msg)) => Err((
                        ScriptRunStatus::Failed,
                        "TypeError".to_string(),
                        msg,
                        String::new(),
                    )),
                }
            },
        );

        let logs = log_state
            .lock()
            .map(|g| g.lines.clone())
            .unwrap_or_default();

        match exec_outcome {
            Ok(next_config) => {
                let diff = if compute_diff {
                    diff_yaml(config, &next_config, 1000)
                } else {
                    DiffResult::default()
                };
                ScriptRunResult {
                    status: ScriptRunStatus::Success,
                    config: Some(next_config),
                    logs,
                    diff,
                    error_name: String::new(),
                    error_message: String::new(),
                    error_stack: String::new(),
                    error_line: None,
                    error_column: None,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                }
            }
            Err((status, name, msg, stack)) => make_err(status, &name, msg, stack, logs),
        }
    }
}

unsafe extern "C" fn reject_module_loader(
    ctx: *mut qjs::JSContext,
    _module_name: *const std::ffi::c_char,
    _opaque: *mut std::ffi::c_void,
) -> *mut qjs::JSModuleDef {
    let msg = CString::new("模块加载已被禁用").unwrap();
    unsafe {
        qjs::JS_ThrowTypeError(ctx, msg.as_ptr());
    }
    std::ptr::null_mut()
}

fn compile_only_check(ctx: &Ctx<'_>, source: &str) -> Result<(), SyntaxDiagnostic> {
    let filename = CString::new("<editor>").unwrap();
    let mut bytes = source.as_bytes().to_vec();
    let len = bytes.len();
    bytes.push(0);
    unsafe {
        let raw_ctx = ctx.as_raw().as_ptr();
        let val = qjs::JS_Eval(
            raw_ctx,
            bytes.as_ptr().cast(),
            len as _,
            filename.as_ptr(),
            (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32,
        );
        if qjs::JS_IsException(val) {
            let exc = qjs::JS_GetException(raw_ctx);
            let exc_val = Value::from_raw(ctx.clone(), exc);
            let (name, msg, stack) = extract_js_exception_parts(&exc_val);
            let (line, col) = extract_line_col(&stack)
                .or_else(|| extract_line_col(&msg))
                .unwrap_or((1, 1));
            return Err(SyntaxDiagnostic {
                name: if name.is_empty() {
                    "SyntaxError".to_string()
                } else {
                    name
                },
                message: if msg.is_empty() {
                    "JavaScript 语法错误".to_string()
                } else {
                    msg
                },
                line: line.saturating_sub(1),
                column: col.saturating_sub(1),
            });
        }
        qjs::JS_FreeValue(raw_ctx, val);
    }
    Ok(())
}

fn eval_global_with_filename<'js>(
    ctx: &Ctx<'js>,
    source: &str,
    filename: &str,
) -> Result<(), CaughtError<'js>> {
    let fname = CString::new(filename).unwrap_or_else(|_| CString::new("<script>").unwrap());
    let mut bytes = source.as_bytes().to_vec();
    let len = bytes.len();
    bytes.push(0);
    unsafe {
        let raw_ctx = ctx.as_raw().as_ptr();
        let val = qjs::JS_Eval(
            raw_ctx,
            bytes.as_ptr().cast(),
            len as _,
            fname.as_ptr(),
            qjs::JS_EVAL_TYPE_GLOBAL as i32,
        );
        if qjs::JS_IsException(val) {
            return Err(CaughtError::from_error(ctx, rquickjs::Error::Exception));
        }
        qjs::JS_FreeValue(raw_ctx, val);
    }
    Ok(())
}

fn resolve_promise_sync<'js>(
    _rt: &Runtime,
    ctx: &Ctx<'js>,
    promise: &rquickjs::Promise<'js>,
    cancel_flag: &AtomicBool,
    timed_out: &AtomicBool,
    deadline: Instant,
) -> Result<Value<'js>, (ScriptRunStatus, String, String, String)> {
    use rquickjs::promise::PromiseState;
    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err((
                ScriptRunStatus::Canceled,
                "CancelError".to_string(),
                "脚本执行已取消".to_string(),
                String::new(),
            ));
        }
        if timed_out.load(Ordering::SeqCst) || Instant::now() >= deadline {
            timed_out.store(true, Ordering::SeqCst);
            return Err((
                ScriptRunStatus::TimedOut,
                "TimeoutError".to_string(),
                "异步脚本执行超时".to_string(),
                String::new(),
            ));
        }

        match promise.state() {
            PromiseState::Resolved => {
                return match promise.result::<Value<'js>>() {
                    Some(Ok(v)) => Ok(v),
                    Some(Err(e)) => {
                        let caught = CaughtError::from_error(ctx, e);
                        Err(classify_error(caught, cancel_flag, timed_out, false))
                    }
                    None => Ok(Value::new_undefined(ctx.clone())),
                };
            }
            PromiseState::Rejected => {
                return match promise.result::<Value<'js>>() {
                    Some(Err(e)) => {
                        let caught = CaughtError::from_error(ctx, e);
                        Err(classify_error(caught, cancel_flag, timed_out, false))
                    }
                    _ => Err((
                        ScriptRunStatus::Failed,
                        "Error".to_string(),
                        "main() 返回的 Promise 被拒绝".to_string(),
                        String::new(),
                    )),
                };
            }
            PromiseState::Pending => {
                let mut job_ctx: *mut qjs::JSContext = std::ptr::null_mut();
                let rc = unsafe {
                    let raw_rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
                    qjs::JS_ExecutePendingJob(raw_rt, &mut job_ctx)
                };
                if rc > 0 {
                    continue;
                } else if rc == 0 {
                    return Err((
                        ScriptRunStatus::TimedOut,
                        "TimeoutError".to_string(),
                        "main() 返回的 Promise 永远不会完成：脚本没有可用的定时器、I/O 或网络接口"
                            .to_string(),
                        String::new(),
                    ));
                } else {
                    let caught = CaughtError::from_error(ctx, rquickjs::Error::Exception);
                    return Err(classify_error(caught, cancel_flag, timed_out, false));
                }
            }
        }
    }
}

struct ConsoleBuffer {
    lines: Vec<ConsoleLogLine>,
    total_bytes: usize,
    max_entries: usize,
    truncated_notified: bool,
}

impl ConsoleBuffer {
    fn push(&mut self, level: ScriptLogLevel, message: String) {
        if self.lines.len() >= self.max_entries || self.total_bytes >= MAX_CONSOLE_BYTES {
            if !self.truncated_notified {
                self.truncated_notified = true;
                self.lines.push(ConsoleLogLine {
                    level: ScriptLogLevel::Warning,
                    message: "console 日志已达上限，后续日志已忽略".to_string(),
                });
            }
            return;
        }
        let line = truncate_chars(&message, MAX_LINE_CHARS);
        self.total_bytes = self.total_bytes.saturating_add(line.len());
        self.lines.push(ConsoleLogLine {
            level,
            message: line,
        });
    }
}

fn install_console<'js>(ctx: &Ctx<'js>, buf: Arc<Mutex<ConsoleBuffer>>) -> rquickjs::Result<()> {
    let console = Object::new(ctx.clone())?;
    for (method, level) in [
        ("log", ScriptLogLevel::Info),
        ("info", ScriptLogLevel::Info),
        ("warn", ScriptLogLevel::Warning),
        ("error", ScriptLogLevel::Error),
        ("debug", ScriptLogLevel::Debug),
        ("trace", ScriptLogLevel::Debug),
    ] {
        let buf_c = buf.clone();
        let func = Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, args: Rest<Value<'js>>| -> rquickjs::Result<()> {
                let mut parts = Vec::with_capacity(args.0.len());
                for val in &args.0 {
                    parts.push(format_console_arg(&ctx, val)?);
                }
                if let Ok(mut g) = buf_c.lock() {
                    g.push(level, parts.join(" "));
                }
                Ok(())
            },
        )?;
        console.set(method, func)?;
    }
    ctx.globals().set("console", console)?;
    Ok(())
}

fn format_console_arg<'js>(ctx: &Ctx<'js>, val: &Value<'js>) -> rquickjs::Result<String> {
    let out = match val.type_of() {
        Type::Undefined => "undefined".to_string(),
        Type::Null => "null".to_string(),
        Type::Bool => val.as_bool().unwrap_or(false).to_string(),
        Type::Int => val.as_int().unwrap_or(0).to_string(),
        Type::Float => val.as_float().unwrap_or(0.0).to_string(),
        Type::String => val
            .as_string()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_default(),
        Type::BigInt => val
            .as_big_int()
            .and_then(|b| b.clone().to_i64().ok())
            .map(|n| format!("{n}n"))
            .unwrap_or_else(|| "[BigInt]".to_string()),
        _ => match ctx.json_stringify(val.clone()) {
            Ok(Some(s)) => s
                .to_string()
                .unwrap_or_else(|_| "[无法序列化的值]".to_string()),
            Ok(None) => "[无法序列化的值]".to_string(),
            Err(rquickjs::Error::Exception) => {
                // Check if interrupted (do not swallow timeout/cancel interrupt)
                let exc = ctx.catch();
                let (_, msg, _) = extract_js_exception_parts(&exc);
                if msg.contains("interrupted") {
                    let _ = ctx.throw(exc);
                    return Err(rquickjs::Error::Exception);
                }
                "[无法序列化的值]".to_string()
            }
            Err(_) => "[无法序列化的值]".to_string(),
        },
    };
    Ok(truncate_chars(&out, MAX_ARG_CHARS))
}

fn yaml_to_js<'js>(ctx: &Ctx<'js>, node: &YamlNode, depth: usize) -> Result<Value<'js>, String> {
    if depth > MAX_RETURN_DEPTH {
        return Err(format!("配置嵌套深度超过上限（{MAX_RETURN_DEPTH}）"));
    }
    match node {
        YamlNode::Null { .. } => Ok(Value::new_null(ctx.clone())),
        YamlNode::Scalar {
            scalar_type, value, ..
        } => match scalar_type {
            ScalarType::Null => Ok(Value::new_null(ctx.clone())),
            ScalarType::Bool => Ok(Value::new_bool(ctx.clone(), value == "true")),
            ScalarType::Int => {
                if let Ok(n) = value.parse::<i64>() {
                    if let Ok(i) = i32::try_from(n) {
                        Ok(Value::new_int(ctx.clone(), i))
                    } else {
                        Ok(Value::new_float(ctx.clone(), n as f64))
                    }
                } else {
                    rquickjs::String::from_str(ctx.clone(), value)
                        .map(Value::from_string)
                        .map_err(|e| format!("构造 JS 字符串失败：{e}"))
                }
            }
            ScalarType::Double => {
                let f = value.parse::<f64>().unwrap_or(0.0);
                Ok(Value::new_float(ctx.clone(), f))
            }
            ScalarType::String => rquickjs::String::from_str(ctx.clone(), value)
                .map(Value::from_string)
                .map_err(|e| format!("构造 JS 字符串失败：{e}")),
        },
        YamlNode::Sequence { items, .. } => {
            let arr =
                rquickjs::Array::new(ctx.clone()).map_err(|e| format!("创建 JS 数组失败：{e}"))?;
            for (idx, item) in items.iter().enumerate() {
                let v = yaml_to_js(ctx, item, depth + 1)?;
                arr.set(idx, v)
                    .map_err(|e| format!("设置 JS 数组元素失败：{e}"))?;
            }
            Ok(arr.into_value())
        }
        YamlNode::Mapping { entries, .. } => {
            let obj = Object::new(ctx.clone()).map_err(|e| format!("创建 JS 对象失败：{e}"))?;
            for (k, v) in entries {
                let jv = yaml_to_js(ctx, v, depth + 1)?;
                obj.set(k.as_str(), jv)
                    .map_err(|e| format!("设置 JS 对象属性失败：{e}"))?;
            }
            Ok(obj.into_value())
        }
    }
}

enum ConvertError {
    Canceled,
    TimedOut,
    LimitExceeded(String),
    InvalidValue(String),
}

struct ConvertCtx<'a> {
    nodes: usize,
    bytes: usize,
    max_bytes: usize,
    ancestors: HashSet<usize>,
    cancel: &'a AtomicBool,
    timed_out: &'a AtomicBool,
    deadline: Instant,
}

impl ConvertCtx<'_> {
    fn check_interrupted(&self) -> Result<(), ConvertError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(ConvertError::Canceled);
        }
        if self.timed_out.load(Ordering::SeqCst) || Instant::now() >= self.deadline {
            self.timed_out.store(true, Ordering::SeqCst);
            return Err(ConvertError::TimedOut);
        }
        Ok(())
    }

    fn charge(&mut self, add_nodes: usize, add_bytes: usize) -> Result<(), ConvertError> {
        self.nodes = self.nodes.saturating_add(add_nodes);
        if self.nodes > MAX_CONVERTED_NODES {
            return Err(ConvertError::LimitExceeded(format!(
                "脚本返回的配置节点数超过上限（最多 {MAX_CONVERTED_NODES} 个节点）"
            )));
        }
        self.bytes = self
            .bytes
            .saturating_add(add_nodes.saturating_mul(NODE_OVERHEAD_BYTES))
            .saturating_add(add_bytes);
        if self.bytes > self.max_bytes {
            return Err(ConvertError::LimitExceeded(format!(
                "脚本返回的配置体积超过上限（{} MB）",
                self.max_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    }
}

fn js_to_yaml_root<'js>(
    ctx: &Ctx<'js>,
    val: &Value<'js>,
    conv: &mut ConvertCtx<'_>,
) -> Result<YamlNode, ConvertError> {
    if val.type_of() != Type::Object || val.is_array() || !is_plain_object(ctx, val) {
        return Err(ConvertError::InvalidValue(
            "main() 必须返回一个普通配置对象（Object）".to_string(),
        ));
    }
    js_to_yaml(ctx, val, "", 0, conv)
}

fn is_plain_object<'js>(ctx: &Ctx<'js>, val: &Value<'js>) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    let Some(proto) = obj.get_prototype() else {
        // Object.create(null) has null prototype -> plain object
        return true;
    };
    let Ok(obj_ctor) = ctx.globals().get::<_, Object>("Object") else {
        return false;
    };
    let Ok(obj_proto) = obj_ctor.get::<_, Value>("prototype") else {
        return false;
    };
    raw_obj_ptr(&proto.into_value()) == raw_obj_ptr(&obj_proto)
}

fn raw_obj_ptr<'js>(val: &Value<'js>) -> usize {
    unsafe {
        let raw = val.as_raw();
        if qjs::JS_VALUE_GET_TAG(raw) == qjs::JS_TAG_OBJECT {
            qjs::JS_VALUE_GET_PTR(raw) as usize
        } else {
            0
        }
    }
}

fn js_to_yaml<'js>(
    ctx: &Ctx<'js>,
    val: &Value<'js>,
    path: &str,
    depth: usize,
    conv: &mut ConvertCtx<'_>,
) -> Result<YamlNode, ConvertError> {
    conv.check_interrupted()?;
    if depth > MAX_RETURN_DEPTH {
        return Err(ConvertError::LimitExceeded(format!(
            "配置对象嵌套深度超过上限（{MAX_RETURN_DEPTH}）"
        )));
    }

    let loc = if path.is_empty() { "返回值" } else { path };

    match val.type_of() {
        Type::Null | Type::Undefined => {
            conv.charge(1, 0)?;
            Ok(YamlNode::null())
        }
        Type::Bool => {
            conv.charge(1, 0)?;
            Ok(YamlNode::bool(val.as_bool().unwrap_or(false)))
        }
        Type::Int => {
            conv.charge(1, 0)?;
            Ok(YamlNode::int(val.as_int().unwrap_or(0) as i64))
        }
        Type::Float => {
            let n = val.as_float().unwrap_or(f64::NAN);
            if !n.is_finite() {
                return Err(ConvertError::InvalidValue(format!(
                    "{loc} 包含非有限数值（NaN/Infinity）"
                )));
            }
            conv.charge(1, 0)?;
            if n.floor() == n && (-9223372036854775808.0..9223372036854775808.0).contains(&n) {
                Ok(YamlNode::int(n as i64))
            } else {
                Ok(YamlNode::double(n))
            }
        }
        Type::String => {
            let s = val
                .as_string()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_default();
            conv.charge(1, s.len())?;
            Ok(YamlNode::string(s))
        }
        Type::Array => {
            let ptr = raw_obj_ptr(val);
            if ptr != 0 && !conv.ancestors.insert(ptr) {
                return Err(ConvertError::InvalidValue(format!("{loc} 存在循环引用")));
            }
            let arr = val.as_array().expect("array");
            let len = arr.len();
            // Sparse array pre-check
            let rem_nodes = MAX_CONVERTED_NODES.saturating_sub(conv.nodes);
            let rem_bytes = conv.max_bytes.saturating_sub(conv.bytes);
            if len > rem_nodes || len.saturating_mul(NODE_OVERHEAD_BYTES) > rem_bytes {
                if ptr != 0 {
                    conv.ancestors.remove(&ptr);
                }
                return Err(ConvertError::LimitExceeded(format!(
                    "{loc} 数组长度（{len}）超过允许的配置规模上限"
                )));
            }
            conv.charge(1, 0)?;
            let mut items = Vec::with_capacity(len);
            for i in 0..len {
                conv.check_interrupted()?;
                let elem: Value = arr
                    .get(i)
                    .unwrap_or_else(|_| Value::new_undefined(ctx.clone()));
                let child_path = format!("{path}[{i}]");
                let node = if elem.is_undefined() {
                    conv.charge(1, 0)?;
                    YamlNode::null()
                } else {
                    js_to_yaml(ctx, &elem, &child_path, depth + 1, conv)?
                };
                items.push(node);
            }
            if ptr != 0 {
                conv.ancestors.remove(&ptr);
            }
            Ok(YamlNode::sequence(items))
        }
        Type::Object => {
            if !is_plain_object(ctx, val) {
                return Err(ConvertError::InvalidValue(format!(
                    "{loc} 包含不支持的对象类型（仅允许普通 Object，不支持 Date/Map/Set/RegExp 等）"
                )));
            }
            let ptr = raw_obj_ptr(val);
            if ptr != 0 && !conv.ancestors.insert(ptr) {
                return Err(ConvertError::InvalidValue(format!("{loc} 存在循环引用")));
            }
            conv.charge(1, 0)?;
            let obj = val.as_object().expect("object");
            let mut entries = Vec::new();
            let filter = Filter::new().string().enum_only();
            for prop in obj.own_props::<String, Value>(filter) {
                conv.check_interrupted()?;
                let Ok((k, v)) = prop else {
                    if ptr != 0 {
                        conv.ancestors.remove(&ptr);
                    }
                    return Err(ConvertError::InvalidValue(format!(
                        "读取 {loc} 属性时发生错误"
                    )));
                };
                if v.is_undefined() {
                    continue;
                }
                conv.charge(0, k.len())?;
                let child_path = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                let child_node = js_to_yaml(ctx, &v, &child_path, depth + 1, conv)?;
                entries.push((k, child_node));
            }
            if ptr != 0 {
                conv.ancestors.remove(&ptr);
            }
            Ok(YamlNode::mapping(entries))
        }
        Type::Function | Type::Constructor => Err(ConvertError::InvalidValue(format!(
            "{loc} 包含不支持的类型：Function"
        ))),
        Type::Symbol => Err(ConvertError::InvalidValue(format!(
            "{loc} 包含不支持的类型：Symbol"
        ))),
        Type::BigInt => Err(ConvertError::InvalidValue(format!(
            "{loc} 包含不支持的类型：BigInt"
        ))),
        other => Err(ConvertError::InvalidValue(format!(
            "{loc} 包含不支持的值类型：{other:?}"
        ))),
    }
}

fn extract_js_exception_parts<'js>(val: &Value<'js>) -> (String, String, String) {
    if let Some(obj) = val.as_object() {
        let name = obj
            .get::<_, String>("name")
            .unwrap_or_else(|_| "Error".to_string());
        let msg = obj.get::<_, String>("message").unwrap_or_default();
        let stack = obj.get::<_, String>("stack").unwrap_or_default();
        if !msg.is_empty() || !stack.is_empty() {
            return (name, msg, stack);
        }
    }
    if let Some(s) = val.as_string().and_then(|s| s.to_string().ok()) {
        return ("Error".to_string(), s, String::new());
    }
    (
        "Error".to_string(),
        "脚本抛出了未知异常".to_string(),
        String::new(),
    )
}

fn classify_error<'js>(
    caught: CaughtError<'js>,
    cancel_flag: &AtomicBool,
    timed_out: &AtomicBool,
    limit_exceeded: bool,
) -> (ScriptRunStatus, String, String, String) {
    let (name, msg, stack) = match caught {
        CaughtError::Exception(exc) => (
            exc.message()
                .map(|_| "Error".to_string())
                .unwrap_or_else(|| "Error".to_string()),
            exc.message().unwrap_or_else(|| exc.to_string()),
            exc.stack().unwrap_or_default(),
        ),
        CaughtError::Value(val) => extract_js_exception_parts(&val),
        CaughtError::Error(err) => ("Error".to_string(), err.to_string(), String::new()),
    };

    if cancel_flag.load(Ordering::SeqCst) {
        return (
            ScriptRunStatus::Canceled,
            "CancelError".to_string(),
            "脚本执行已取消".to_string(),
            stack,
        );
    }
    if timed_out.load(Ordering::SeqCst) {
        return (
            ScriptRunStatus::TimedOut,
            "TimeoutError".to_string(),
            "脚本执行超时".to_string(),
            stack,
        );
    }
    let lower = msg.to_ascii_lowercase();
    if limit_exceeded
        || lower.contains("out of memory")
        || lower.contains("allocation failed")
        || msg.contains("内存不足")
    {
        return (
            ScriptRunStatus::MemoryExceeded,
            "RangeError".to_string(),
            format!("脚本超出内存限制：{msg}"),
            stack,
        );
    }
    (ScriptRunStatus::Failed, name, msg, stack)
}

fn extract_line_col(text: &str) -> Option<(usize, usize)> {
    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let re = LOC_RE.get_or_init(|| Regex::new(r":(\d+):(\d+)").expect("loc regex"));
    let caps = re.captures(text)?;
    let line = caps[1].parse::<usize>().ok()?;
    let col = caps[2].parse::<usize>().ok()?;
    Some((line, col))
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
