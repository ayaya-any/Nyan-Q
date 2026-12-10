pub mod downloader;
pub mod engine;
pub mod pipeline;
pub mod repository;
pub mod types;

pub const DEFAULT_NEW_SCRIPT_TEMPLATE: &str = r#"// Nyan-Q JavaScript 配置覆写脚本
// 入口函数接收当前配置对象与订阅名称，返回修改后的配置对象。
function main(config, profileName) {
  console.log(`正在处理订阅: ${profileName}`);
  return config;
}
"#;

#[cfg(test)]
mod tests {
    use crate::engine::ScriptEngine;
    use crate::pipeline::{PipelineRequest, ScriptPipeline};
    use crate::repository::ScriptRepository;
    use crate::types::{
        ScriptExecutionLimits, ScriptRunStatus, ScriptScope, ScriptSourceKind, ScriptStep,
    };
    use nyanq_core::types::AppSettings;
    use nyanq_core::yaml_doc::YamlDocument;

    #[test]
    fn quickjs_sync_and_async_main_work() {
        let doc = YamlDocument::parse("proxies: []\nrules:\n  - MATCH,DIRECT\n").unwrap();
        let src = r#"
function main(config, profileName) {
    console.log("profile:", profileName);
    config.rules.unshift("DOMAIN-SUFFIX,demo.nyanq,DIRECT");
    return config;
}
"#;
        let res = ScriptEngine::execute(
            "test",
            src,
            &doc.root,
            "MySub",
            &ScriptExecutionLimits::default(),
            true,
            None,
        );
        assert_eq!(res.status, ScriptRunStatus::Success);
        assert_eq!(res.logs.len(), 1);
        assert!(res.logs[0].message.contains("MySub"));
        assert_eq!(res.diff.total, 1);

        let async_src = r#"
async function main(config) {
    const rule = await Promise.resolve("DOMAIN-SUFFIX,async.nyanq,DIRECT");
    config.rules.unshift(rule);
    return config;
}
"#;
        let res2 = ScriptEngine::execute(
            "async",
            async_src,
            &doc.root,
            "MySub",
            &ScriptExecutionLimits::default(),
            false,
            None,
        );
        assert_eq!(res2.status, ScriptRunStatus::Success);
    }

    #[test]
    fn quickjs_sandbox_blocks_infinite_loop_pending_promise_and_bad_types() {
        let doc = YamlDocument::parse("proxies: []\nrules: []\n").unwrap();
        let limits = ScriptExecutionLimits {
            timeout_ms: 150,
            ..Default::default()
        };
        let res = ScriptEngine::execute(
            "loop",
            "function main(c) { while (true) {} return c; }",
            &doc.root,
            "Sub",
            &limits,
            false,
            None,
        );
        assert_eq!(res.status, ScriptRunStatus::TimedOut);

        let pending = ScriptEngine::execute(
            "pending",
            "function main() { return new Promise(() => {}); }",
            &doc.root,
            "Sub",
            &limits,
            false,
            None,
        );
        assert_eq!(pending.status, ScriptRunStatus::TimedOut);
        assert!(pending.error_message.contains("Promise"));

        let bad_date = ScriptEngine::execute(
            "date",
            "function main(c) { c.bad = new Date(); return c; }",
            &doc.root,
            "Sub",
            &limits,
            false,
            None,
        );
        assert_eq!(bad_date.status, ScriptRunStatus::Failed);
        assert!(bad_date.error_message.contains("bad"));

        let cycle = ScriptEngine::execute(
            "cycle",
            "function main(c) { c.selfRef = c; return c; }",
            &doc.root,
            "Sub",
            &limits,
            false,
            None,
        );
        assert_eq!(cycle.status, ScriptRunStatus::Failed);
        assert!(cycle.error_message.contains("循环引用"));
    }

    #[test]
    fn repository_versioning_bindings_and_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = ScriptRepository::open(dir.path());
        let s1 = repo
            .create_script(
                "Global Rule",
                "function main(c){ c.rules.unshift('DOMAIN,a.test,DIRECT'); return c; }",
                ScriptSourceKind::Local,
                "",
                "",
                true,
                "",
                "",
            )
            .unwrap();
        let s2 = repo
            .create_script(
                "Profile Rule",
                "function main(c){ c.rules.unshift('DOMAIN,b.test,DIRECT'); return c; }",
                ScriptSourceKind::Local,
                "",
                "",
                true,
                "",
                "",
            )
            .unwrap();
        repo.set_bindings(
            &s2.id,
            false,
            &["p1".to_string()],
            &["p1".to_string(), "p2".to_string()],
        )
        .unwrap();

        let steps_p1 = repo.resolve_steps("p1");
        assert_eq!(steps_p1.len(), 2);
        assert_eq!(steps_p1[0].scope, ScriptScope::Global);
        assert_eq!(steps_p1[1].scope, ScriptScope::Profile);
        assert_eq!(repo.resolve_steps("p2").len(), 1);

        let v1_id = s1.versions[0].id.clone();
        let (updated, changed) = repo
            .update_content(
                &s1.id,
                "function main(c){ c.rules.unshift('DOMAIN,v2.test,DIRECT'); return c; }",
                "v2",
                true,
            )
            .unwrap();
        assert!(changed);
        assert_eq!(updated.versions.len(), 2);
        let rolled = repo.restore_version(&s1.id, &v1_id).unwrap();
        assert_eq!(rolled.versions.len(), 3);

        let pipeline = ScriptPipeline::run_on_worker_thread(
            PipelineRequest {
                raw_yaml: "mixed-port: 1234\nproxies: []\nrules:\n  - MATCH,DIRECT\n".to_string(),
                profile_name: "Test".to_string(),
                settings: AppSettings {
                    mixed_port: 7890,
                    controller_port: 9090,
                    secret: "sec".to_string(),
                    ..Default::default()
                },
                steps: vec![ScriptStep {
                    id: s1.id.clone(),
                    name: s1.name.clone(),
                    scope: ScriptScope::Global,
                    source: "function main(c){ c['mixed-port'] = 6666; c.rules.unshift('DOMAIN,x.test,DIRECT'); return c; }".to_string(),
                    sha256: String::new(),
                    integrity_error: None,
                }],
                limits: ScriptExecutionLimits::default(),
                stop_on_error: true,
                apply_client_settings: true,
                compute_diff: true,
            },
            None,
        );
        assert!(pipeline.ok, "pipeline failed: {}", pipeline.error);
        // Managed settings MUST override script's attempt to change mixed-port!
        assert!(pipeline.final_yaml.contains("mixed-port: 7890"));
        assert!(!pipeline.final_yaml.contains("6666"));
        assert!(pipeline.final_yaml.contains("DOMAIN,x.test,DIRECT"));
    }
}
