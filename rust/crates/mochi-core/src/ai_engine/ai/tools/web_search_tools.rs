use super::{host::ToolHost, ToolArgs, ToolExecutor, ToolOutcome};
use crate::ai::permission::AiToolAction;
use std::sync::Arc;
pub struct WebSearchExecutor(pub Arc<dyn ToolHost>);
impl ToolExecutor for WebSearchExecutor {
    fn handles(&self, name: &str) -> bool {
        name == "web_search" && self.0.supports_web_search()
    }
    fn required_actions(&self, _: &str, _: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        vec![(AiToolAction::NetworkAccess, None)]
    }
    fn call(&self, _: &str, args: &ToolArgs) -> ToolOutcome {
        let query = args.str_opt("query").ok_or("缺少query")?;
        let domains = args
            .str_array("domains")
            .into_iter()
            .map(|raw| {
                let raw = raw
                    .trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://");
                url::Url::parse(&format!("https://{raw}"))
                    .ok()
                    .filter(|u| {
                        u.username().is_empty()
                            && u.password().is_none()
                            && u.port().is_none()
                            && u.path() == "/"
                            && u.query().is_none()
                            && u.fragment().is_none()
                    })
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .ok_or("搜索限制需要纯域名，不包含路径、端口或认证信息".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        if domains.len() > 100 {
            return Err("搜索域名最多100个".into());
        }
        let mut result = self.0.web_search_scoped(query, &domains)?;
        let limit = args.i64_opt("maxResults").unwrap_or(5).clamp(1, 10) as usize;
        let sources = result["sources"]
            .as_array()
            .ok_or("搜索服务没有返回 sources")?
            .iter()
            .filter(|source| {
                domains.is_empty()
                    || source["url"]
                        .as_str()
                        .and_then(|u| url::Url::parse(u).ok())
                        .and_then(|u| u.host_str().map(str::to_owned))
                        .is_some_and(|host| {
                            domains
                                .iter()
                                .any(|d| host == *d || host.ends_with(&format!(".{d}")))
                        })
            })
            .take(limit)
            .cloned()
            .collect::<Vec<_>>();
        if sources.is_empty() {
            return Err("没有符合域名限制的可引用结果".into());
        }
        result["sources"] = serde_json::json!(sources);
        result["query"] = serde_json::json!(query);
        result["results"] = serde_json::json!(sources
            .iter()
            .map(|s| serde_json::json!({"title":s["title"],"url":s["url"],"snippet":""}))
            .collect::<Vec<_>>());
        Ok(result)
    }
}
