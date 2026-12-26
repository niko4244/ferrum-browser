//! Inline JavaScript through the Boa engine, with a small browser bridge:
//! `console.*`, `document.title`, `document.write`, `document.getElementById`,
//! `window.location`, `alert`, and a synchronous `setTimeout` shim.

use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{js_string, Context, JsResult, JsValue, NativeFunction, Source};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct JsExecution {
    pub logs: Vec<String>,
    pub title: Option<String>,
    pub location: Option<String>,
    /// Text passed to `document.write` / `writeln`, in call order.
    pub writes: String,
}

/// One element of the page, handed to the JavaScript bridge so scripts can walk
/// `document.body.children` and call `document.querySelectorAll`.
#[derive(Clone, Debug, Default)]
pub struct JsElement {
    pub tag: String,
    pub id: String,
    pub classes: String,
    pub lang: String,
    /// True when the element is a direct child of `<body>`.
    pub is_body_child: bool,
}

#[derive(Default)]
struct Bridge {
    logs: Vec<String>,
    writes: String,
    ids: HashMap<String, String>,
}

thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::new(Bridge::default());
}

fn argument_strings(args: &[JsValue], context: &mut Context) -> Vec<String> {
    args.iter()
        .map(|arg| {
            arg.to_string(context)
                .map(|value| value.to_std_string_escaped())
                .unwrap_or_else(|_| "[unprintable]".to_string())
        })
        .collect()
}

fn js_console_log(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let text = argument_strings(args, context).join(" ");
    BRIDGE.with(|bridge| bridge.borrow_mut().logs.push(text));
    Ok(JsValue::undefined())
}

fn js_alert(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let text = argument_strings(args, context).join(" ");
    BRIDGE.with(|bridge| bridge.borrow_mut().logs.push(format!("[alert] {text}")));
    Ok(JsValue::undefined())
}

fn js_write(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let text = argument_strings(args, context).concat();
    BRIDGE.with(|bridge| bridge.borrow_mut().writes.push_str(&text));
    Ok(JsValue::undefined())
}

fn js_insert_html(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // `insertAdjacentHTML` and `prepend` append their HTML to the write buffer,
    // which the engine injects into the document before layout.
    if let Some(html) = args.first() {
        if let Ok(value) = html.to_string(context) {
            BRIDGE.with(|bridge| bridge.borrow_mut().writes.push_str(&value.to_std_string_escaped()));
        }
    }
    Ok(JsValue::undefined())
}

fn js_get_element_by_id(
    _this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let id = args
        .first()
        .and_then(|value| value.to_string(context).ok())
        .map(|value| value.to_std_string_escaped())
        .unwrap_or_default();
    let lookup = BRIDGE.with(|bridge| bridge.borrow().ids.get(&id).cloned());
    let Some(text) = lookup else {
        return Ok(JsValue::null());
    };
    let style = ObjectInitializer::new(context).build();
    let mut element = ObjectInitializer::new(context);
    element
        .property(js_string!("id"), js_string!(id.as_str()), Attribute::all())
        .property(js_string!("textContent"), js_string!(text.as_str()), Attribute::all())
        .property(js_string!("innerText"), js_string!(text.as_str()), Attribute::all())
        .property(js_string!("innerHTML"), js_string!(text.as_str()), Attribute::all())
        .property(js_string!("style"), style, Attribute::all());
    Ok(element.build().into())
}

fn js_set_timeout(_this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // Timers are executed synchronously during page load. This keeps the
    // engine deterministic and lets simple countdown/redirect scripts work.
    if let Some(callback) = args.first() {
        if let Some(callable) = callback.as_callable() {
            let _ = callable.call(&JsValue::undefined(), &[], context);
        }
    }
    Ok(JsValue::from(0))
}

fn eval_string(context: &mut Context, source: &str) -> Option<String> {
    context
        .eval(Source::from_bytes(source))
        .ok()
        .and_then(|value| value.to_string(context).ok())
        .map(|value| value.to_std_string_escaped())
}

/// Execute scripts in order in one shared JavaScript realm.
///
/// `ids` maps element ids to their text content so simple scripts can read
/// `document.getElementById(id).textContent`. `scripts` are full source texts.
/// `base_url` is the document URL used for `location.href`.
pub fn execute(
    base_url: &str,
    initial_title: &str,
    ids: &[(String, String)],
    elements: &[JsElement],
    scripts: &[String],
) -> JsExecution {
    BRIDGE.with(|bridge| {
        let mut bridge = bridge.borrow_mut();
        bridge.logs.clear();
        bridge.writes.clear();
        bridge.ids = ids.iter().cloned().collect();
    });

    let mut context = Context::default();

    let location = {
        let mut init = ObjectInitializer::new(&mut context);
        init.property(js_string!("href"), js_string!(base_url), Attribute::all())
            .property(js_string!("protocol"), js_string!(protocol_of(base_url)), Attribute::all());
        init.build()
    };

    let document = {
        let mut init = ObjectInitializer::new(&mut context);
        init.property(js_string!("title"), js_string!(initial_title), Attribute::all())
            .function(
                NativeFunction::from_fn_ptr(js_write),
                js_string!("write"),
                1,
            )
            .function(
                NativeFunction::from_fn_ptr(js_write),
                js_string!("writeln"),
                1,
            )
            .function(
                NativeFunction::from_fn_ptr(js_get_element_by_id),
                js_string!("getElementById"),
                1,
            );
        init.build()
    };

    let console = {
        let mut init = ObjectInitializer::new(&mut context);
        for name in ["log", "info", "warn", "error", "debug"] {
            init.function(
                NativeFunction::from_fn_ptr(js_console_log),
                js_string!(name),
                1,
            );
        }
        init.build()
    };

    let window = {
        let mut init = ObjectInitializer::new(&mut context);
        init.property(js_string!("document"), document.clone(), Attribute::all())
            .property(js_string!("location"), location.clone(), Attribute::all())
            .property(js_string!("console"), console.clone(), Attribute::all())
            .function(NativeFunction::from_fn_ptr(js_alert), js_string!("alert"), 1)
            .function(
                NativeFunction::from_fn_ptr(js_set_timeout),
                js_string!("setTimeout"),
                2,
            );
        init.build()
    };

    let _ = context.register_global_property(js_string!("document"), document, Attribute::all());
    let _ = context.register_global_property(js_string!("console"), console, Attribute::all());
    let _ = context.register_global_property(js_string!("location"), location, Attribute::all());
    let _ = context.register_global_property(js_string!("window"), window, Attribute::all());
    let _ = context.register_global_property(js_string!("self"), context.global_object(), Attribute::all());
    let _ = context.register_global_builtin_callable(
        js_string!("alert"),
        1,
        NativeFunction::from_fn_ptr(js_alert),
    );
    let _ = context.register_global_builtin_callable(
        js_string!("setTimeout"),
        2,
        NativeFunction::from_fn_ptr(js_set_timeout),
    );
    let _ = context.register_global_builtin_callable(
        js_string!("__ferrum_insert_html"),
        1,
        NativeFunction::from_fn_ptr(js_insert_html),
    );

    // Minimal DOM surface for document.body, children and querySelectorAll.
    let rows: Vec<[serde_json::Value; 5]> = elements
        .iter()
        .map(|element| {
            [
                serde_json::Value::String(element.tag.clone()),
                serde_json::Value::String(element.id.clone()),
                serde_json::Value::String(element.classes.clone()),
                serde_json::Value::String(element.lang.clone()),
                serde_json::Value::from(element.is_body_child),
            ]
        })
        .collect();
    let data = serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_string());
    let bootstrap = format!(
        r#"(function () {{
  var info = {data};
  function makeEl(row) {{
    var el = {{
      tagName: String(row[0]).toUpperCase(),
      nodeName: String(row[0]).toUpperCase(),
      id: row[1],
      className: row[2],
      lang: row[3],
      style: {{}},
      children: []
    }};
    el.insertAdjacentHTML = function (position, html) {{ __ferrum_insert_html(String(html)); }};
    el.prepend = function () {{}};
    el.append = function () {{}};
    el.appendChild = function (child) {{ return child; }};
    el.setAttribute = function (name, value) {{ el[name] = String(value); }};
    el.getAttribute = function (name) {{ return Object.prototype.hasOwnProperty.call(el, name) ? el[name] : null; }};
    el.querySelectorAll = function (selector) {{ return document.querySelectorAll(selector); }};
    el.querySelector = function (selector) {{ return document.querySelectorAll(selector)[0] || null; }};
    return el;
  }}
  var all = info.map(makeEl);
  document.documentElement = makeEl(["html", "", "", "", 0]);
  document.head = makeEl(["head", "", "", "", 0]);
  document.body = makeEl(["body", "", "", "", 0]);
  for (var i = 0; i < info.length; i++) {{
    if (info[i][4]) {{ document.body.children.push(all[i]); }}
  }}
  document.createElement = function (tag) {{ return makeEl([String(tag), "", "", "", 0]); }};
  document.querySelectorAll = function (selector) {{
    var sel = String(selector).trim();
    var out = [];
    if (!sel) {{ return out; }}
    for (var i = 0; i < all.length; i++) {{
      var el = all[i];
      var matched = false;
      if (sel.charAt(0) === '#') {{ matched = el.id === sel.slice(1); }}
      else if (sel.charAt(0) === '.') {{ matched = (' ' + el.className + ' ').indexOf(' ' + sel.slice(1) + ' ') >= 0; }}
      else {{ matched = el.tagName.toLowerCase() === sel.toLowerCase(); }}
      if (matched) {{ out.push(el); }}
    }}
    return out;
  }};
  document.querySelector = function (selector) {{
    var list = document.querySelectorAll(selector);
    return list.length ? list[0] : null;
  }};
}})();"#
    );
    if let Err(error) = context.eval(Source::from_bytes(&bootstrap)) {
        BRIDGE.with(|bridge| {
            bridge
                .borrow_mut()
                .logs
                .push(format!("[js bridge setup error] {error}"));
        });
    }

    let languages = context
        .eval(Source::from_bytes("['en-US', 'en']"))
        .unwrap_or_else(|_| JsValue::undefined());
    let navigator = {
        let mut init = ObjectInitializer::new(&mut context);
        init.property(js_string!("languages"), languages, Attribute::all())
            .property(js_string!("language"), js_string!("en-US"), Attribute::all());
        init.build()
    };
    let _ = context.register_global_property(js_string!("navigator"), navigator, Attribute::all());

    for (index, script) in scripts.iter().enumerate() {
        if script.trim().is_empty() {
            continue;
        }
        if let Err(error) = context.eval(Source::from_bytes(script)) {
            BRIDGE.with(|bridge| {
                bridge
                    .borrow_mut()
                    .logs
                    .push(format!("[js error in script #{}] {error}", index + 1));
            });
        }
    }
    // Fire the common load hooks after all scripts have run.
    let _ = context.eval(Source::from_bytes(
        "if (typeof window.onload === 'function') { window.onload(); }",
    ));

    let final_title = eval_string(&mut context, "String(document.title)").unwrap_or_default();
    let final_location = eval_string(
        &mut context,
        "String((window.location && window.location.href) || location.href || '')",
    )
    .unwrap_or_default();
    let _ = context.run_jobs();

    BRIDGE.with(|bridge| {
        let bridge = bridge.borrow();
        JsExecution {
            logs: bridge.logs.clone(),
            title: (!final_title.is_empty() && final_title != initial_title).then_some(final_title),
            location: (!final_location.is_empty() && final_location != base_url)
                .then_some(final_location),
            writes: bridge.writes.clone(),
        }
    })
}

fn protocol_of(url: &str) -> &str {
    url.split_once(':').map(|(scheme, _)| scheme).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_scripts_and_captures_bridge_state() {
        let ids = vec![("app".to_string(), "Hello from DOM".to_string())];
        let scripts = vec![
            "console.log('boot', 1 + 1); document.title = 'Changed';".to_string(),
            "document.write('<p>' + document.getElementById('app').textContent + '</p>'); location.href = 'https://example.test/next';".to_string(),
        ];
        let result = execute("https://example.test/", "Initial", &ids, &[], &scripts);
        assert_eq!(result.logs, vec!["boot 2"]);
        assert_eq!(result.title.as_deref(), Some("Changed"));
        assert_eq!(result.location.as_deref(), Some("https://example.test/next"));
        assert!(result.writes.contains("Hello from DOM"));
    }

    #[test]
    fn exposes_body_children_and_query_selector_all() {
        let elements = vec![
            JsElement { tag: "p".to_string(), lang: "en".to_string(), is_body_child: true, ..JsElement::default() },
            JsElement { tag: "p".to_string(), lang: "fr".to_string(), is_body_child: true, ..JsElement::default() },
        ];
        let script = r#"
            var B = document.body;
            B.children[0].insertAdjacentHTML('afterend', '<p>inserted</p>');
            var P = [...B.querySelectorAll('p')];
            P[0].lang = 'en';
            var hit = navigator.languages.some(function (l) { return P.some(function (p) { return p.lang === l; }); });
            console.log('nodes', P.length, hit);
        "#
        .to_string();
        let result = execute("https://example.test/", "T", &[], &elements, &[script]);
        assert_eq!(result.logs, vec!["nodes 2 true"]);
        assert!(result.writes.contains("<p>inserted</p>"));
    }

    #[test]
    fn reports_syntax_errors_without_panicking() {
        let result = execute("https://example.test/", "T", &[], &[], &["function (".to_string()]);
        assert!(result.logs.iter().any(|line| line.contains("js error")));
    }
}
