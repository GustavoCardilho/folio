use std::collections::HashSet;

use folio_flow::{
    builtin_template, builtin_templates, can_connect, catalogue, compatible_next_steps, is_valid,
    node_outputs, plan, step_spec, validate, BatchMode, ConnectionError, CreatedBy, Edge,
    ErrorPolicy, Flow, FlowNode, Item, ItemKind, ParamType, PasswordKind, Position, StepGroup,
    BUILTIN_TEMPLATE_ENTRIES, ERROR_OUTPUT, FLOW_VERSION, MAIN_OUTPUT, UNKNOWN_OUTPUT,
};
use serde_json::{json, Value};

fn node(id: &str, kind: &str, params: Value) -> FlowNode {
    FlowNode {
        id: id.into(),
        kind: kind.into(),
        name: None,
        params: params.as_object().cloned().unwrap_or_default(),
        position: Position::default(),
        on_error: ErrorPolicy::Stop,
        retries: 0,
        keep: false,
    }
}

#[test]
fn flow_exact_json_roundtrip() {
    let raw = r#"{
      "v": 1,
      "id": "flow_1",
      "name": "Faturas e artigos",
      "enabled": true,
      "createdBy": "user",
      "outputFolder": "/tmp/out",
      "nodes": [
        {
          "id": "t1",
          "kind": "trigger.manual",
          "name": "Inicio",
          "params": {},
          "position": { "x": 10.5, "y": 20.0 },
          "onError": "stop",
          "retries": 0,
          "keep": false
        },
        {
          "id": "n1",
          "kind": "pdf.convert",
          "params": { "includeFigures": true },
          "position": { "x": 200.0, "y": 20.0 },
          "onError": "branch",
          "retries": 2,
          "keep": true
        }
      ],
      "edges": [
        { "from": "t1", "output": "main", "to": "n1" }
      ]
    }"#;

    let flow: Flow = serde_json::from_str(raw).expect("flow json should parse");
    assert_eq!(flow.v, FLOW_VERSION);
    assert_eq!(flow.created_by, CreatedBy::User);
    assert_eq!(flow.nodes[1].on_error, ErrorPolicy::Branch);
    assert_eq!(flow.nodes[1].retries, 2);
    assert!(flow.nodes[1].keep);

    let serialized: Value = serde_json::to_value(&flow).unwrap();
    assert_eq!(serialized["v"], 1);
    assert_eq!(serialized["createdBy"], "user");
    assert_eq!(serialized["outputFolder"], "/tmp/out");
    assert_eq!(serialized["nodes"][1]["onError"], "branch");
    assert!(serialized["nodes"][1].get("name").is_none());

    let reparsed: Flow = serde_json::from_value(serialized).unwrap();
    assert_eq!(flow, reparsed);
}

#[test]
fn item_exact_json_roundtrip() {
    let item = Item::note(
        "/tmp/note.md",
        Some("# Title".into()),
        "paper.pdf",
    );
    let val = serde_json::to_value(&item).unwrap();
    assert_eq!(
        val,
        json!({
            "file": "/tmp/note.md",
            "kind": "note",
            "text": "# Title",
            "source": "paper.pdf"
        })
    );
    let back: Item = serde_json::from_value(val).unwrap();
    assert_eq!(item, back);
}

#[test]
fn catalogue_integrity_and_serialisation() {
    let steps = catalogue();
    // 4 triggers + 10 PDF + 2 AI + 3 Logic + 4 Output = 23 steps
    assert_eq!(steps.len(), 23);

    let mut kinds = HashSet::new();
    let mut group_counts = std::collections::HashMap::new();
    for spec in steps {
        assert!(kinds.insert(spec.kind), "duplicate step kind {}", spec.kind);
        *group_counts.entry(spec.group).or_insert(0usize) += 1;

        let mut param_names = HashSet::new();
        for p in spec.params {
            assert!(
                param_names.insert(p.name),
                "duplicate param {} in {}",
                p.name,
                spec.kind
            );
            // Default values must match enum/bounds when non-empty.
            if p.kind == ParamType::Enum {
                let default_str = p.default.to_json();
                assert!(
                    p.enum_values.contains(&default_str.as_str().unwrap()),
                    "invalid enum default for {}.{}",
                    spec.kind,
                    p.name
                );
            }
        }

        if spec.is_trigger() {
            assert!(spec.input.accepts.is_empty());
            assert_eq!(spec.batch_mode, BatchMode::None);
        } else {
            assert!(!spec.input.accepts.is_empty());
        }
    }

    assert_eq!(group_counts[&StepGroup::Trigger], 4);
    assert_eq!(group_counts[&StepGroup::Pdf], 10);
    assert_eq!(group_counts[&StepGroup::Ai], 2);
    assert_eq!(group_counts[&StepGroup::Logic], 3);
    assert_eq!(group_counts[&StepGroup::Output], 4);

    // Password steps must never declare password parameters.
    let protect = step_spec("pdf.protect").unwrap();
    assert_eq!(protect.requires_password, Some(PasswordKind::Protect));
    assert!(protect.can_pause);
    assert!(protect.params.is_empty());

    let unlock = step_spec("pdf.unlock").unwrap();
    assert_eq!(unlock.requires_password, Some(PasswordKind::Unlock));
    assert!(unlock.can_pause);
    assert!(unlock.params.is_empty());

    // Must serialize cleanly to JSON for UI and CLI (`workflow steps`).
    let json_text = serde_json::to_string_pretty(steps).expect("catalogue must serialize");
    let parsed: Value = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 23);
}

#[test]
fn connection_rules_and_compatible_next_steps() {
    let mut decide = node(
        "decide",
        "ai.decide",
        json!({
            "question": "Qual tipo?",
            "choices": [
                { "id": "article", "label": "Artigo" },
                { "id": "invoice", "label": "Fatura" }
            ]
        }),
    );
    decide.on_error = ErrorPolicy::Branch;

    let flow = Flow {
        v: 1,
        id: "conn_test".into(),
        name: "Connection test".into(),
        enabled: false,
        created_by: CreatedBy::User,
        output_folder: None,
        max_ai_calls: None,
        nodes: vec![
            node("trig", "trigger.folder", json!({ "path": "~/Downloads" })),
            decide,
            node("conv", "pdf.convert", json!({})),
            node("rot", "pdf.rotate", json!({ "turn": "right" })),
            node("extract", "pdf.extract_text", json!({})),
            node("ask", "ai.ask", json!({ "instruction": "Resuma" })),
        ],
        edges: vec![
            Edge {
                from: "trig".into(),
                output: MAIN_OUTPUT.into(),
                to: "decide".into(),
            },
            Edge {
                from: "decide".into(),
                output: "article".into(),
                to: "conv".into(),
            },
        ],
    };

    // Dynamic ports on ai.decide include article, invoice, unknown, and error (onError=branch).
    let ports = node_outputs(flow.node("decide").unwrap(), &[ItemKind::Pdf]);
    let port_ids: Vec<&str> = ports.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(port_ids, vec!["article", "invoice", UNKNOWN_OUTPUT, ERROR_OUTPUT]);

    // Valid connections
    assert_eq!(can_connect(&flow, "decide", "invoice", "rot"), Ok(()));
    assert_eq!(can_connect(&flow, "decide", UNKNOWN_OUTPUT, "ask"), Ok(()));
    assert_eq!(can_connect(&flow, "decide", ERROR_OUTPUT, "ask"), Ok(()));
    assert_eq!(can_connect(&flow, "conv", MAIN_OUTPUT, "ask"), Ok(()));

    // Incompatible: pdf.convert outputs Note, pdf.rotate accepts only Pdf.
    assert!(matches!(
        can_connect(&flow, "conv", MAIN_OUTPUT, "rot"),
        Err(ConnectionError::IncompatibleTypes { .. })
    ));
    // Incompatible: pdf.extract_text outputs Text, pdf.rotate accepts only Pdf.
    assert!(matches!(
        can_connect(&flow, "extract", MAIN_OUTPUT, "rot"),
        Err(ConnectionError::IncompatibleTypes { .. })
    ));

    // Structural rejections
    assert_eq!(
        can_connect(&flow, "rot", MAIN_OUTPUT, "rot"),
        Err(ConnectionError::SelfLoop)
    );
    assert_eq!(
        can_connect(&flow, "conv", MAIN_OUTPUT, "trig"),
        Err(ConnectionError::TargetIsTrigger)
    );
    assert_eq!(
        can_connect(&flow, "decide", "article", "conv"),
        Err(ConnectionError::DuplicateEdge)
    );
    assert_eq!(
        can_connect(&flow, "conv", MAIN_OUTPUT, "decide"),
        Err(ConnectionError::WouldCreateCycle)
    );
    assert!(matches!(
        can_connect(&flow, "decide", "bogus", "rot"),
        Err(ConnectionError::UnknownOutput { .. })
    ));

    // compatible_next_steps for pdf.convert (Note output) must NOT include PDF-only tools.
    let after_convert: Vec<&str> = compatible_next_steps(&flow, "conv", MAIN_OUTPUT)
        .into_iter()
        .map(|s| s.kind)
        .collect();
    assert!(!after_convert.contains(&"pdf.rotate"));
    assert!(after_convert.contains(&"ai.ask"));
    assert!(after_convert.contains(&"output.save_copy"));
    assert!(after_convert.contains(&"output.open_panel"));
    assert!(!after_convert.iter().any(|k| k.starts_with("trigger.")));
}

#[test]
fn all_six_builtin_templates_are_valid_and_plannable() {
    assert_eq!(BUILTIN_TEMPLATE_ENTRIES.len(), 6);
    let templates = builtin_templates();
    assert_eq!(templates.len(), 6);

    let mut ids = HashSet::new();
    for tpl in &templates {
        assert!(ids.insert(tpl.flow.id.clone()), "duplicate template id {}", tpl.flow.id);
        assert!(!tpl.flow.enabled, "template '{}' should start disabled", tpl.slug);
        let problems = validate(&tpl.flow);
        assert!(
            problems.is_empty(),
            "template '{}' failed validation: {problems:#?}",
            tpl.slug
        );
        assert!(is_valid(&tpl.flow));
        let p = plan(&tpl.flow).expect("valid template must plan");
        assert_eq!(p.order.len(), tpl.flow.nodes.len());
    }

    // Verify the invoice/article example from the design doc is shipped.
    let triage = builtin_template("downloads-triage").expect("downloads-triage template exists");
    assert!(triage.nodes.iter().any(|n| n.kind == "trigger.folder"));
    assert!(triage.nodes.iter().any(|n| n.kind == "ai.decide"));
    assert!(triage.nodes.iter().any(|n| n.kind == "pdf.convert"));
    assert!(triage.nodes.iter().any(|n| n.kind == "pdf.number_pages"));
    assert!(triage.nodes.iter().any(|n| n.kind == "output.save_copy"));
}
