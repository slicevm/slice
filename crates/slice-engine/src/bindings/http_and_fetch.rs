//! Inbound HTTP Request/Response Bridge (`__slice_http_*`) and Outbound `fetch` (`Shard 10`) Host Bindings.

use crate::bindings::helpers::{
    active_tenant_id_or_default, bytes_to_js_uint8_array, extract_buffer_source_bytes,
    js_string_to_utf8_bytes, record_boa_violation_once,
};
use crate::boa_realm::{
    BOA_ACTIVE_TENANT, BOA_DET_STATE, BOA_EGRESS_SECRETS, BOA_FETCH_MOCKS, BOA_HTTP_REQ,
    BOA_HTTP_RES, BOA_WS_UPGRADED, DIRTY_FETCH_MOCK, mark_subsystem_dirty,
};
use crate::event_loop::enqueue_async_fetch;
use crate::outbound_http::{execute_outbound_fetch_with_redirects, parse_outbound_http_url};
use crate::state_and_kv::{edge_kv_get, edge_kv_set, verify_egress_secrets_slice};

pub(crate) fn register_http_bridge_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsNativeError, JsValue as BoaVal, NativeFunction, js_string};
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_http_method"), ctx)
        .unwrap_or(false)
    {
        return;
    }

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_headers_all"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let json = BOA_HTTP_REQ.with(|r| {
                let borrow = r.borrow();
                serde_json::to_string(&borrow.headers[..borrow.headers_len])
                    .unwrap_or_else(|_| "[]".to_string())
            });
            Ok(BoaVal::from(js_string!(json)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_method"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let s = BOA_HTTP_REQ.with(|r| r.borrow().method.clone());
            Ok(BoaVal::from(js_string!(s)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_url"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let url = BOA_HTTP_REQ.with(|r| {
                let borrow = r.borrow();
                let mut host = "localhost";
                for (k, v) in &borrow.headers[..borrow.headers_len] {
                    if k.eq_ignore_ascii_case("host") && !v.is_empty() {
                        host = v.as_str();
                        break;
                    }
                }
                let path = if borrow.path.is_empty() {
                    "/"
                } else {
                    borrow.path.as_str()
                };
                let needs_leading_slash = !path.starts_with('/');
                let q = borrow.query.as_str();
                let mut s = String::with_capacity(
                    7 + host.len() + usize::from(needs_leading_slash) + path.len() + q.len() + 1,
                );
                s.push_str("http://");
                s.push_str(host);
                if needs_leading_slash {
                    s.push('/');
                }
                s.push_str(path);
                if !q.is_empty() {
                    s.push('?');
                    s.push_str(q);
                }
                s
            });
            Ok(BoaVal::from(js_string!(url)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_path"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let s = BOA_HTTP_REQ.with(|r| r.borrow().path.clone());
            Ok(BoaVal::from(js_string!(s)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_query"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let s = BOA_HTTP_REQ.with(|r| r.borrow().query.clone());
            Ok(BoaVal::from(js_string!(s)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_tenant"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let s = BOA_HTTP_REQ.with(|r| r.borrow().tenant_id.clone());
            Ok(BoaVal::from(js_string!(s)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_body"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let s = BOA_HTTP_REQ.with(|r| {
                let borrow = r.borrow();
                if borrow.has_raw_body_bytes
                    && borrow.body.is_empty()
                    && !borrow.body_bytes.is_empty()
                {
                    String::from_utf8_lossy(&borrow.body_bytes).into_owned()
                } else {
                    borrow.body.clone()
                }
            });
            Ok(BoaVal::from(js_string!(s)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_body_bytes"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, context| {
            BOA_HTTP_REQ.with(|r| {
                let borrow = r.borrow();
                let bytes: &[u8] = if borrow.has_raw_body_bytes {
                    &borrow.body_bytes
                } else {
                    borrow.body.as_bytes()
                };
                bytes_to_js_uint8_array(bytes, context)
            })
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_header"),
        1,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let key = args
                .first()
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let found = BOA_HTTP_REQ.with(|r| {
                let borrow = r.borrow();
                borrow.headers[..borrow.headers_len]
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                    .map(|(_, v)| v.clone())
            });
            match found {
                Some(v) => Ok(BoaVal::from(js_string!(v))),
                None => Ok(BoaVal::null()),
            }
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_mark_ws_upgrade"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            BOA_WS_UPGRADED.with(|w| w.set(true));
            Ok(BoaVal::undefined())
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_respond"),
        4,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let status = args
                .first()
                .and_then(|v| v.as_number())
                .map(|n| n as u16)
                .unwrap_or(200);
            let (body, body_bytes) = match args.get(1) {
                Some(val) if val.as_object().is_some() => {
                    let bytes = extract_buffer_source_bytes(val, context)?;
                    (String::new(), Some(bytes))
                }
                Some(val) => {
                    let s = val.to_string(context)?.to_std_string_escaped();
                    (s, None)
                }
                None => (String::new(), None),
            };
            let content_type = args
                .get(2)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_else(|| "application/json".to_string());
            let headers_json = args
                .get(3)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();

            let has_secrets = BOA_EGRESS_SECRETS.with(|s| !s.borrow().is_empty());
            if has_secrets {
                let tenant_id = active_tenant_id_or_default();
                let dlp_res = BOA_EGRESS_SECRETS.with(|s| {
                    let egress_secrets = s.borrow();
                    let body_check = if let Some(ref raw) = body_bytes {
                        let lossy = String::from_utf8_lossy(raw);
                        verify_egress_secrets_slice(&tenant_id, &egress_secrets, &lossy)
                    } else {
                        verify_egress_secrets_slice(&tenant_id, &egress_secrets, &body)
                    };
                    body_check
                        .and_then(|()| {
                            verify_egress_secrets_slice(&tenant_id, &egress_secrets, &content_type)
                        })
                        .and_then(|()| {
                            verify_egress_secrets_slice(&tenant_id, &egress_secrets, &headers_json)
                        })
                });
                if let Err(violation) = dlp_res {
                    let msg = violation.to_string();
                    record_boa_violation_once(violation);
                    return Err(JsNativeError::error().with_message(msg).into());
                }
            }

            let extra_headers: Vec<(String, String)> = if headers_json.is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&headers_json).unwrap_or_default()
            };
            BOA_HTTP_RES.with(|res| {
                *res.borrow_mut() = Some((status, body, body_bytes, content_type, extra_headers));
            });
            Ok(BoaVal::undefined())
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_stream_is_supported"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let supported =
                crate::isolate::http_and_ws::BOA_LIVE_HTTP_STREAM.with(|s| s.borrow().is_some());
            Ok(BoaVal::from(supported))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_stream_is_disconnected"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let disconnected = crate::isolate::http_and_ws::BOA_LIVE_HTTP_STREAM.with(|s| {
                s.borrow()
                    .as_ref()
                    .is_some_and(|w| w.is_client_disconnected())
            });
            Ok(BoaVal::from(disconnected))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_stream_start"),
        3,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let status = args
                .first()
                .and_then(|v| v.as_number())
                .map(|n| n as u16)
                .unwrap_or(200);
            let content_type = args
                .get(1)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_else(|| "application/octet-stream".to_string());
            let headers_json = args
                .get(2)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();

            let has_secrets = BOA_EGRESS_SECRETS.with(|s| !s.borrow().is_empty());
            if has_secrets {
                let tenant_id = active_tenant_id_or_default();
                let (dlp_res, secrets_clone) = BOA_EGRESS_SECRETS.with(|s| {
                    let egress_secrets = s.borrow();
                    let res =
                        verify_egress_secrets_slice(&tenant_id, &egress_secrets, &content_type)
                            .and_then(|()| {
                                verify_egress_secrets_slice(
                                    &tenant_id,
                                    &egress_secrets,
                                    &headers_json,
                                )
                            });
                    (res, egress_secrets.clone())
                });
                if let Err(violation) = dlp_res {
                    let msg = violation.to_string();
                    record_boa_violation_once(violation);
                    return Err(JsNativeError::error().with_message(msg).into());
                }
                crate::isolate::http_and_ws::BOA_LIVE_STREAM_DLP.with(|d| {
                    *d.borrow_mut() = Some(slice_sandbox::RollingEgressDlpScanner::new(
                        tenant_id,
                        secrets_clone,
                    ));
                });
            }

            let extra_headers: Vec<(String, String)> = if headers_json.is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&headers_json).unwrap_or_default()
            };
            let ok = crate::isolate::http_and_ws::BOA_LIVE_HTTP_STREAM.with(|s| {
                if let Some(ref mut writer) = *s.borrow_mut() {
                    if writer
                        .start_chunked(status, &content_type, &extra_headers)
                        .is_ok()
                    {
                        crate::isolate::http_and_ws::BOA_LIVE_STREAM_ACTIVE.with(|a| a.set(true));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            });
            Ok(BoaVal::from(ok))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_stream_chunk"),
        1,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let bytes: Vec<u8> = match args.first() {
                Some(val) if val.is_undefined() || val.is_null() => return Ok(BoaVal::from(true)),
                Some(val) if val.as_object().is_some() => {
                    extract_buffer_source_bytes(val, context)?
                }
                Some(val) => {
                    let s = val.to_string(context)?;
                    js_string_to_utf8_bytes(&s)
                }
                None => return Ok(BoaVal::from(true)),
            };
            if bytes.is_empty() {
                return Ok(BoaVal::from(true));
            }
            let dlp_err = crate::isolate::http_and_ws::BOA_LIVE_STREAM_DLP.with(|d| {
                if let Some(ref mut scanner) = *d.borrow_mut() {
                    scanner.scan_chunk(&bytes).err()
                } else {
                    None
                }
            });
            if let Some(violation) = dlp_err {
                let msg = violation.to_string();
                record_boa_violation_once(violation);
                crate::bindings::helpers::trip_isolate_oom_limits(context);
                return Err(JsNativeError::error().with_message(msg).into());
            }
            let ok = crate::isolate::http_and_ws::BOA_LIVE_HTTP_STREAM.with(|s| {
                if let Some(ref mut writer) = *s.borrow_mut() {
                    writer.write_chunk(&bytes).is_ok()
                } else {
                    false
                }
            });
            Ok(BoaVal::from(ok))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_http_stream_end"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            crate::isolate::http_and_ws::BOA_LIVE_HTTP_STREAM.with(|s| {
                if let Some(ref mut writer) = *s.borrow_mut() {
                    let _ = writer.finish_chunked();
                }
            });
            Ok(BoaVal::undefined())
        }),
    );
}

fn extract_fetch_body_bytes(
    arg: Option<&boa_engine::JsValue>,
    context: &mut boa_engine::Context,
) -> boa_engine::JsResult<Vec<u8>> {
    let Some(v) = arg else {
        return Ok(Vec::new());
    };
    if v.is_undefined() || v.is_null() {
        return Ok(Vec::new());
    }
    if v.as_object().is_some() {
        return extract_buffer_source_bytes(v, context);
    }
    let js_s = v.to_string(context)?;
    Ok(js_string_to_utf8_bytes(&js_s))
}

enum OutboundFetchPreflight {
    ImmediateJson(String),
    Miss {
        url: String,
        method: String,
        headers_json: String,
        body: Vec<u8>,
        redirect_mode: String,
        tenant_id: String,
        cassette_key: String,
    },
}

fn preflight_outbound_fetch(
    args: &[boa_engine::JsValue],
    context: &mut boa_engine::Context,
) -> boa_engine::JsResult<OutboundFetchPreflight> {
    let url = args
        .first()
        .map(|v| v.to_string(context))
        .transpose()?
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default();
    let method = args
        .get(1)
        .map(|v| v.to_string(context))
        .transpose()?
        .map(|s| s.to_std_string_escaped().to_ascii_uppercase())
        .unwrap_or_else(|| "GET".to_string());
    let headers_json = args
        .get(2)
        .map(|v| v.to_string(context))
        .transpose()?
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_else(|| "[]".to_string());
    let body = extract_fetch_body_bytes(args.get(3), context)?;
    let redirect_mode = args
        .get(4)
        .map(|v| v.to_string(context))
        .transpose()?
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_else(|| "follow".to_string());

    let Some(parts) = parse_outbound_http_url(&url) else {
        let err_json =
            serde_json::json!({ "__error": format!("Invalid outbound URL: {}", url) }).to_string();
        return Ok(OutboundFetchPreflight::ImmediateJson(err_json));
    };

    // 1. Ring 4 Egress DLP always runs first, even for in-memory mocks/cassettes.
    if let Err(err_msg) = crate::outbound_http::check_boa_outbound_fetch_dlp_for_host(
        &parts,
        &url,
        &headers_json,
        &body,
    ) {
        let err_json = serde_json::json!({ "__error": err_msg }).to_string();
        return Ok(OutboundFetchPreflight::ImmediateJson(err_json));
    }

    // 2. Check in-memory mocks and recorded cassettes before network OCap (`#244`):
    //    mock hits perform zero network I/O or DNS resolution.
    let method_url_key = format!("{} {}", method, url);
    if let Some(mock_json) = BOA_FETCH_MOCKS.with(|m| {
        let map = m.borrow();
        map.get(&method_url_key)
            .or_else(|| map.get(&url))
            .or_else(|| {
                url.split_once('?').and_then(|(base, _)| {
                    map.get(&format!("{} {}", method, base))
                        .or_else(|| map.get(base))
                })
            })
            .cloned()
    }) {
        return Ok(OutboundFetchPreflight::ImmediateJson(mock_json));
    }

    let cassette_key = format!("fetch_cassette:{}:{}", method, url);
    let tenant_id = BOA_ACTIVE_TENANT.with(|t| t.borrow().clone());
    if let Some(cassette_json) = edge_kv_get(&tenant_id, &cassette_key) {
        return Ok(OutboundFetchPreflight::ImmediateJson(cassette_json));
    }

    // 3. On miss, enforce Cloud Metadata SSRF shield + OCap host allowlist before live network I/O.
    if let Err(err_msg) = crate::outbound_http::check_boa_outbound_fetch_ocap(&parts) {
        let err_json = serde_json::json!({ "__error": err_msg }).to_string();
        return Ok(OutboundFetchPreflight::ImmediateJson(err_json));
    }

    Ok(OutboundFetchPreflight::Miss {
        url,
        method,
        headers_json,
        body,
        redirect_mode,
        tenant_id,
        cassette_key,
    })
}

pub(crate) fn register_shard10_outbound_fetch_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_fetch_try_fast"), ctx)
        .unwrap_or(false)
    {
        return;
    }
    crate::bindings::wintertc::register_buffer_host_functions(ctx);

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_mock_fetch"),
        2,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let key = args
                .first()
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let payload = args
                .get(1)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            if !key.is_empty() && !payload.is_empty() {
                mark_subsystem_dirty(DIRTY_FETCH_MOCK);
                BOA_FETCH_MOCKS.with(|m| {
                    m.borrow_mut().insert(key, payload);
                });
            }
            Ok(BoaVal::undefined())
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_fetch_sync"),
        5,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let (url, method, headers_json, body, redirect_mode, tenant_id, cassette_key) =
                match preflight_outbound_fetch(args, context)? {
                    OutboundFetchPreflight::ImmediateJson(json) => {
                        return Ok(BoaVal::from(js_string!(json)));
                    }
                    OutboundFetchPreflight::Miss {
                        url,
                        method,
                        headers_json,
                        body,
                        redirect_mode,
                        tenant_id,
                        cassette_key,
                    } => (
                        url,
                        method,
                        headers_json,
                        body,
                        redirect_mode,
                        tenant_id,
                        cassette_key,
                    ),
                };

            let req_headers: Vec<(String, String)> =
                serde_json::from_str(&headers_json).unwrap_or_default();
            match execute_outbound_fetch_with_redirects(
                &url,
                &method,
                &req_headers,
                &body,
                &redirect_mode,
            ) {
                Ok(resp_json) => {
                    if BOA_DET_STATE.with(|s| s.get().is_some()) {
                        edge_kv_set(&tenant_id, &cassette_key, &resp_json, 0);
                    }
                    Ok(BoaVal::from(js_string!(resp_json)))
                }
                Err(err_msg) => {
                    let err_json = serde_json::json!({ "__error": err_msg }).to_string();
                    Ok(BoaVal::from(js_string!(err_json)))
                }
            }
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_fetch_try_fast"),
        5,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            match preflight_outbound_fetch(args, context)? {
                OutboundFetchPreflight::ImmediateJson(json) => Ok(BoaVal::from(js_string!(json))),
                OutboundFetchPreflight::Miss { .. } => Ok(BoaVal::from(js_string!(""))),
            }
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_fetch_enqueue"),
        8,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let url = args
                .first()
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let method = args
                .get(1)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped().to_ascii_uppercase())
                .unwrap_or_else(|| "GET".to_string());
            let headers_json = args
                .get(2)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_else(|| "[]".to_string());
            let body = extract_fetch_body_bytes(args.get(3), context)?;
            let redirect_mode = args
                .get(4)
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_else(|| "follow".to_string());
            let Some(resolve_fn) = args.get(5).and_then(|v| v.as_object()) else {
                return Ok(BoaVal::from(0));
            };
            let Some(reject_fn) = args.get(6).and_then(|v| v.as_object()) else {
                return Ok(BoaVal::from(0));
            };
            let signal_obj = args.get(7).and_then(|v| v.as_object());

            let req_headers: Vec<(String, String)> =
                serde_json::from_str(&headers_json).unwrap_or_default();
            let id = enqueue_async_fetch(
                url,
                method,
                req_headers,
                body,
                redirect_mode,
                resolve_fn.clone(),
                reject_fn.clone(),
                signal_obj,
            );
            Ok(BoaVal::from(id as f64))
        }),
    );
}
