//! Agent 37 control plane and sandbox execution use different hosts and authentication headers.
//! https://www.agent37.com/docs/agents-api/instances/create
use crate::boat::shell_quote;
use crate::http::{encode_query, HttpRequest, HttpResponse, Method, ProviderError};
use crate::metadata::BoxMetadata;
use crate::provider::{ExecOutput, ProviderMachine, ProviderSnapshot};
use ghostex_gx_protocol::cloud_box::{CloudBoxSize, CloudBoxState};
use serde_json::{json, Value};
type Answer<T> = Result<T, ProviderError>;

fn api(key: &str, method: Method, path: &str) -> HttpRequest {
    HttpRequest::new(method, format!("https://api.agent37.com/v1/{path}"))
        .bearer(key)
        .timeout(150)
}

pub fn list(key: &str) -> HttpRequest {
    api(key, Method::Get, "instances")
}

pub fn usage(key: &str, today: &str) -> HttpRequest {
    api(
        key,
        Method::Get,
        &format!("usage?from={}-01&to={today}", &today[..7]),
    )
}

/// The UTC days `from` to `to`, both counted.
pub fn usage_between(key: &str, from: &str, to: &str) -> HttpRequest {
    api(key, Method::Get, &format!("usage?from={from}&to={to}"))
}

pub fn get(key: &str, id: &str) -> HttpRequest {
    api(key, Method::Get, &format!("instances/{}", encode_query(id)))
}

pub fn action(key: &str, id: &str, action: &str) -> HttpRequest {
    let path = format!("instances/{}", encode_query(id));
    match action {
        "delete" => api(key, Method::Delete, &path),
        "stop" => api(key, Method::Post, &format!("{path}/stop")),
        _ => api(key, Method::Post, &format!("{path}/start")),
    }
}

pub fn create(
    key: &str,
    meta: &BoxMetadata,
    template: Option<&str>,
    size: &CloudBoxSize,
    idle: u64,
) -> HttpRequest {
    let metadata = meta
        .to_pairs()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    let memory = size.mem_mib / 1024;
    let disk = match memory {
        4 => 4,
        8 => 6,
        16 => 12,
        _ => 24,
    };
    api(key, Method::Post, "instances")
        .header("Idempotency-Key", format!("ghostex-{}-create", meta.box_id))
        .json(json!({
            "name": format!("ghostex-{}", meta.box_id),
            "metadata": metadata,
            "template": template.unwrap_or("agent37-base"),
            "resources": {"cpu": size.vcpus, "memory": memory, "disk": disk},
            "auto_sleep": true,
            "idle_timeout_seconds": idle.saturating_mul(60).clamp(300, 259200)
        }))
}

fn command(key: &str, id: &str, command: String, seconds: u64, root: bool) -> HttpRequest {
    let mut body = json!({"command":format!("export HOME=/home/node PATH=/opt/ghostex/bin:/home/node/.local/bin:$PATH; cd /home/node && {command}")});
    // Only installing the release in /opt needs root. Run chats as the image user.
    if root {
        body["user"] = json!("root");
    }
    HttpRequest::new(
        Method::Post,
        format!(
            "https://sandbox.agent37.app/v1/instances/{}/exec",
            encode_query(id)
        ),
    )
    .header("X-Agent37-Key", key)
    .json(body)
    .timeout(seconds.saturating_add(30))
}

fn decode(bytes: &[u8]) -> String {
    let mut encoded = crate::ticket::base64url_encode(bytes)
        .replace('-', "+")
        .replace('_', "/");
    while !encoded.len().is_multiple_of(4) {
        encoded.push('=');
    }
    format!("printf %s '{encoded}' | base64 -d")
}

pub fn exec(key: &str, id: &str, argv: &[&str], stdin: Option<&str>, seconds: u64) -> HttpRequest {
    let args = argv
        .iter()
        .map(|word| shell_quote(word))
        .collect::<Vec<_>>()
        .join(" ");
    let input = stdin
        .map(|s| format!("{} | ", decode(s.as_bytes())))
        .unwrap_or_default();
    command(
        key,
        id,
        format!("{input}{args}"),
        seconds,
        matches!(argv, ["sh", "-c", _]),
    )
}

pub fn write(key: &str, id: &str, path: &str, bytes: &[u8]) -> HttpRequest {
    write_chunk(key, id, path, bytes, false)
}

// The base image has no Files API. Keep each shell argument below Linux's 128 KiB limit.
pub const CHUNK_SIZE: usize = 72 * 1024;
pub fn write_chunk(key: &str, id: &str, path: &str, bytes: &[u8], append: bool) -> HttpRequest {
    let path = shell_quote(path);
    let redirect = if append { ">>" } else { ">" };
    let script=format!("(umask 077; mkdir -p -- \"$(dirname -- {path})\" && {} {redirect} {path} && chmod 600 -- {path})",decode(bytes));
    command(key, id, script, 120, false)
}

pub fn snapshot(key: &str, id: &str, snapshot_id: &str) -> HttpRequest {
    api(
        key,
        Method::Post,
        &format!("instances/{}/snapshot", encode_query(id)),
    )
    .json(json!({"name":format!("ghostex-{}",snapshot_id.replace('_',"-"))}))
}

pub fn template(key: &str, name: &str, delete: bool) -> HttpRequest {
    api(
        key,
        if delete { Method::Delete } else { Method::Get },
        &format!("templates/{}", encode_query(name)),
    )
}

// Never forward a remote error body: it may echo a credential or the command.
pub fn read(r: &HttpResponse) -> Answer<Value> {
    if (200..300).contains(&r.status) {
        return crate::http::json_or_error(r, "Agent 37");
    }
    let body = serde_json::from_str::<Value>(&r.body).unwrap_or_default();
    let code = body["error"]
        .as_str()
        .or_else(|| body["error"]["code"].as_str())
        .unwrap_or_default();
    let message = match (r.status, code) {
        (401 | 403, _) => "Agent 37 rejected this API key. Check the key and connect again.".into(),
        (_, "instance_limit_reached") => "Agent 37 rejected the box because this account hit its running-memory or box limit (instance_limit_reached). Stop another running box or choose a smaller size.".into(),
        (402, _) => "There isn't enough credit on this Agent 37 account.".into(),
        (_, "no_capacity" | "capacity_unavailable") => "Agent 37 has no machines available for this size. Try again later.".into(),
        _ => format!("Agent 37 couldn't complete the request (HTTP {}).", r.status),
    };
    Err(ProviderError {
        status: r.status,
        code: (!code.is_empty()).then(|| code.to_string()),
        message,
        retryable: r.status >= 500 || r.status == 429,
    })
}

/// Summary of any instance on the Agent 37 account (including non-Ghostex / `box-build` /
/// `ghostex-run` instances, SAF-2) used for accurate quota diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountInstance {
    pub id: String,
    pub name: String,
    pub status: String,
    pub memory_gb: u64,
    pub is_ghostex_chat: bool,
}

/// Parses every instance returned by `GET /v1/instances` without filtering out `box-build` or
/// external instances so `instance_limit_reached` diagnostics report real running RAM usage
/// (CDXC:CloudBoxes 2026-12-27 SAF-2).
pub fn parse_account_inventory(r: &HttpResponse) -> Answer<Vec<AccountInstance>> {
    let items = read(r)?["data"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .filter_map(|v| {
            let id = v["id"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let memory_gb = v["resources"]["memory"]
                .as_u64()
                .or_else(|| v["memory_gb"].as_u64())
                .or_else(|| v["memory"].as_u64())
                .unwrap_or(0);
            Some(AccountInstance {
                id: id.to_string(),
                name: v["name"].as_str().unwrap_or_default().to_string(),
                status: v["status"].as_str().unwrap_or_default().to_string(),
                memory_gb,
                is_ghostex_chat: v["metadata"]["ghostex"] == "1",
            })
        })
        .collect();
    Ok(items)
}

fn invalid() -> ProviderError {
    ProviderError::unexpected("Agent 37 sent an incomplete reply.")
}

fn machine(v: &Value) -> Answer<ProviderMachine> {
    let metadata = serde_json::from_value(v["metadata"].clone())
        .ok()
        .as_ref()
        .and_then(BoxMetadata::from_map);
    let state = match v["status"].as_str().ok_or_else(invalid)? {
        "running" => CloudBoxState::Running,
        "sleeping" => CloudBoxState::Paused,
        "stopped" => CloudBoxState::Stopped,
        "failed" | "error" => CloudBoxState::Failed,
        "deleting" => CloudBoxState::Deleting,
        _ => CloudBoxState::Creating,
    };
    Ok(ProviderMachine {
        provider_box_id: v["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?
            .into(),
        state,
        created_at: metadata.as_ref().and_then(|m| m.created_at.clone()),
        size: metadata.as_ref().and_then(|m| m.size.clone()),
        metadata,
        started_at: None,
        stopped_at: None,
        cost_month_usd: None,
        error: None,
        operation_id: None,
    })
}

pub fn parse_machine(r: &HttpResponse) -> Answer<ProviderMachine> {
    machine(&read(r)?)
}

pub fn parse_list(r: &HttpResponse) -> Answer<Vec<ProviderMachine>> {
    read(r)?["data"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .filter(|v| v["metadata"]["ghostex"] == "1")
        .map(machine)
        .filter(|m| !matches!(m,Ok(m) if m.metadata.is_none()))
        .collect()
}

pub fn parse_usage(r: &HttpResponse, today: &str) -> Answer<(f64, f64)> {
    let v = read(r)?;
    let usd = |v: &Value| {
        v["total_micros"]
            .as_u64()
            .map(|n| n as f64 / 1e6)
            .ok_or_else(invalid)
    };
    let day = v["days"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .find(|d| d["date"] == today)
        .map(usd)
        .transpose()?
        .unwrap_or_default();
    Ok((usd(&v)?, day))
}

/// The dollars of the whole account in those days, and each box's id, dollars and hours awake.
#[allow(clippy::type_complexity)]
pub fn parse_usage_by_box(r: &HttpResponse) -> Answer<(f64, Vec<(String, f64, f64)>)> {
    let v = read(r)?;
    let number = |v: &Value, key: &str| v[key].as_u64().unwrap_or_default() as f64;
    let boxes = v["instances"].as_array().into_iter().flatten();
    Ok((
        v["total_micros"].as_u64().ok_or_else(invalid)? as f64 / 1e6,
        boxes
            .filter_map(|v| {
                Some((
                    v["id"].as_str()?.to_owned(),
                    number(v, "total_micros") / 1e6,
                    number(v, "awake_minutes") / 60.0,
                ))
            })
            .collect(),
    ))
}

pub fn parse_exec(r: &HttpResponse) -> Answer<ExecOutput> {
    let v = read(r)?;
    Ok(ExecOutput {
        exit_code: v["exit_code"].as_i64().ok_or_else(invalid)?,
        stdout: v["stdout"].as_str().unwrap_or_default().into(),
        stderr: v["stderr"].as_str().unwrap_or_default().into(),
        timed_out: false,
    })
}

pub fn parse_write(r: &HttpResponse) -> Answer<Value> {
    if parse_exec(r)?.exit_code != 0 {
        return Err(ProviderError::unexpected(
            "Agent 37 couldn't save the file on the box.",
        ));
    }
    Ok(Value::Null)
}

pub fn parse_snapshot(r: &HttpResponse) -> Answer<ProviderSnapshot> {
    let v = read(r)?;
    let name = v["name"].as_str().ok_or_else(invalid)?.to_owned();
    Ok(ProviderSnapshot {
        provider_snapshot_id: name.clone(),
        name,
        status: match v["status"].as_str().ok_or_else(invalid)? {
            "saving" => "pending",
            status => status,
        }
        .into(),
        source_box_id: None,
        size_bytes: v["size_bytes"].as_u64(),
        created_at: None,
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpBody;
    use ghostex_gx_protocol::cloud_box::CloudProviderId;

    fn reply(status: u16, v: Value) -> HttpResponse {
        HttpResponse {
            status,
            body: v.to_string(),
        }
    }
    fn body(request: HttpRequest) -> Value {
        let Some(HttpBody::Json(body)) = request.body else {
            panic!("expected JSON")
        };
        body
    }

    #[test]
    fn prices_match_the_provisioned_shapes() {
        let provider = CloudProviderId::Agent37;
        let sizes = crate::prices::sizes(&provider);
        assert_eq!(sizes.len(), 4);
        assert_eq!(
            crate::prices::size_or_default(&provider, None).unwrap().id,
            "2x4"
        );
        for (size, (cpu, memory, disk, monthly)) in sizes.iter().zip([
            (2, 4, 4, 4.72),
            (4, 8, 6, 9.28),
            (4, 16, 12, 15.36),
            (4, 32, 24, 27.52),
        ]) {
            let meta = BoxMetadata {
                box_id: "gx_abcdefghijkl".into(),
                size: Some(size.id.clone()),
                ..Default::default()
            };
            let req = create("private", &meta, None, size, 1);
            assert!(req
                .headers
                .iter()
                .any(|(h, v)| h == "Idempotency-Key" && v.contains(&meta.box_id)));
            let json = body(req);
            assert_eq!(
                json["resources"],
                json!({"cpu":cpu,"memory":memory,"disk":disk})
            );
            assert_eq!(json["idle_timeout_seconds"], 300);
            assert_eq!(json["metadata"]["ghostex.box"], meta.box_id);
            assert!(!json.to_string().contains("private"));
            assert_eq!(size.usd_per_hour, Some(monthly / 730.0));
        }
    }

    #[test]
    fn inventory_ignores_other_instances() {
        let r = reply(
            200,
            json!({"data":[{"id":"build","metadata":null},{"id":"mine","metadata":{"ghostex":"1","ghostex.box":"gx_abcdefghijkl"},"status":"sleeping"}]}),
        );
        let machines = parse_list(&r).unwrap();
        assert_eq!(machines.len(), 1);
        assert_eq!(machines[0].state, CloudBoxState::Paused);
        assert_eq!(machines[0].provider_box_id, "mine");
        assert!(action("key", "mine", "resume").url.ends_with("/mine/start"));
        assert!(action("key", "mine", "stop").url.ends_with("/mine/stop"));
        assert_eq!(action("key", "mine", "delete").method, Method::Delete);
    }

    #[test]
    fn refusals_never_echo_remote_text() {
        for (status, code, expected) in [
            (401, "invalid_key", "API key"),
            (409, "instance_limit_reached", "instance_limit_reached"),
            (502, "other", "502"),
        ] {
            let error = read(&reply(
                status,
                json!({"error":{"code":code,"message":"private"}}),
            ))
            .unwrap_err();
            assert!(error.message.contains(expected));
            assert!(!format!("{error:?}").contains("private"));
        }
    }

    #[test]
    fn daily_spend_does_not_replace_the_monthly_cap_total() {
        let r = reply(
            200,
            json!({"total_micros":1500000,"days":[{"date":"2026-12-24","total_micros":37000}]}),
        );
        assert_eq!(parse_usage(&r, "2026-12-24").unwrap(), (1.5, 0.037));
        assert_eq!(parse_usage(&r, "2026-12-25").unwrap(), (1.5, 0.0));
        assert!(parse_usage(&reply(200, json!({})), "2026-12-25").is_err());
    }

    #[test]
    fn snapshots_wait_for_the_template_to_finish() {
        let response = reply(200, json!({"name":"ghostex-gx-abc","status":"saving"}));
        assert_eq!(parse_snapshot(&response).unwrap().status, "pending");
    }

    #[test]
    fn phone_uses_sandbox_auth_and_checks_write_exit_code() {
        let req = exec("private", "mine", &["ghostex", "box", "boot"], None, 30);
        assert_eq!(
            req.url,
            "https://sandbox.agent37.app/v1/instances/mine/exec"
        );
        assert_eq!(
            req.headers,
            vec![("X-Agent37-Key".to_owned(), "private".to_owned())]
        );
        assert!(body(req).get("user").is_none());
        let result=crate::json_api::call("parse",&json!({"provider":"agent37","op":"writeFile","response":{"status":200,"body":"{\"exit_code\":1}"}}).to_string());
        assert!(result.contains("failed"));
    }
}
