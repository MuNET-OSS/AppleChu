use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use quote::ToTokens;
use syn::{
    BinOp, Expr, ExprCall, ExprLit, ExprMacro, ExprPath, ExprUnary, Field, Fields, ImplItem, Item,
    Lit, Member, Pat, Stmt, Type, UnOp,
};

#[derive(Clone, Debug)]
enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Array(Vec<JsonVal>),
}

#[derive(Clone, Debug)]
struct Condition {
    path: String,
    equals: JsonVal,
}

#[derive(Clone, Debug)]
struct OptionMeta {
    value: String,
    label_zh: String,
}

#[derive(Clone, Debug)]
struct EntryMeta {
    key: String,
    field_type: String,
    optional: bool,
    always_emit: bool,
    default: JsonVal,
    initial_value: Option<JsonVal>,
    example: Option<JsonVal>,
    enable_default: Option<JsonVal>,
    min: Option<i64>,
    max: Option<i64>,
    widget: Option<String>,
    unit_zh: Option<String>,
    unit_en: Option<String>,
    validation: Option<String>,
    derived_rule: Option<String>,
    required_when: Option<Condition>,
    enabled_when: Option<Condition>,
    comment: Option<String>,
    comment_before: Option<String>,
    label_zh: Option<String>,
    label_en: Option<String>,
    placeholder_zh: Option<String>,
    options: Vec<OptionMeta>,
}

#[derive(Clone, Debug)]
struct SectionMeta {
    id: String,
    comment: String,
    subtable: bool,
    entries: Vec<EntryMeta>,
}

#[derive(Clone, Debug)]
struct CardMeta {
    title_zh: Option<String>,
    collapsible: bool,
    section: Option<String>,
    fields: Vec<String>,
}

#[derive(Clone, Debug)]
struct PageMeta {
    id: String,
    label_zh: String,
    cards: Vec<CardMeta>,
}

#[derive(Default)]
struct SchemaInfo {
    consts_str: HashMap<String, String>,
    consts_bytes: HashMap<String, Vec<u8>>,
    structs: HashMap<String, Vec<(String, String)>>,
    defaults: HashMap<String, JsonVal>,
    initial_values: HashMap<String, JsonVal>,
    rust_to_toml: HashMap<String, String>,
    toml_to_rust: HashMap<String, String>,
    int_ranges: HashMap<String, (Option<i64>, Option<i64>)>,
    validations: HashMap<String, String>,
    required_when: HashMap<String, Condition>,
}

pub fn generate_config_meta_json(config_crate_root: &Path) -> String {
    let schema_path = config_crate_root.join("src/schema.rs");
    let render_path = config_crate_root.join("src/render.rs");
    let lib_path = config_crate_root.join("src/lib.rs");
    let gui_model_path = config_crate_root.join("../applechu-config-gui/src/model.rs");
    let gui_editor_path = config_crate_root.join("../applechu-config-gui/src/editor.rs");

    for path in [&schema_path, &render_path, &lib_path] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    if gui_model_path.is_file() {
        println!("cargo:rerun-if-changed={}", gui_model_path.display());
    }
    if gui_editor_path.is_file() {
        println!("cargo:rerun-if-changed={}", gui_editor_path.display());
    }

    let lib_ast = parse_file(&lib_path);
    let schema_ast = parse_file(&schema_path);
    let render_ast = parse_file(&render_path);

    let config_version = find_const_int(&lib_ast, "CONFIG_VERSION").unwrap_or(2);
    let schema = extract_schema(&schema_ast);
    let example_keychip = schema
        .consts_str
        .get("EXAMPLE_KEYCHIP")
        .cloned()
        .unwrap_or_else(|| "A69E-01A88888888".to_owned());

    let (header, mut sections) = extract_render(&render_ast, &schema);

    let pages = if gui_model_path.is_file() && gui_editor_path.is_file() {
        let model_ast = parse_file(&gui_model_path);
        let editor_ast = parse_file(&gui_editor_path);
        extract_gui_pages(&model_ast, &editor_ast, &schema, &mut sections)
    } else {
        fallback_pages(&sections)
    };

    render_meta_json(config_version, &example_keychip, &header, &sections, &pages)
}

fn parse_file(path: &Path) -> syn::File {
    let src = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("读取 {} 失败: {err}", path.display()));
    syn::parse_file(&src).unwrap_or_else(|err| panic!("解析 {} AST 失败: {err}", path.display()))
}

fn find_const_int(file: &syn::File, name: &str) -> Option<i64> {
    for item in &file.items {
        if let Item::Const(c) = item {
            if c.ident == name {
                return eval_int(&c.expr);
            }
        }
    }
    None
}

fn extract_schema(file: &syn::File) -> SchemaInfo {
    let mut info = SchemaInfo::default();

    for item in &file.items {
        if let Item::Const(c) = item {
            let name = c.ident.to_string();
            if let Some(s) = eval_str(&c.expr, &info.consts_str) {
                info.consts_str.insert(name, s);
            } else if let Some(bytes) = eval_byte_string(&c.expr) {
                info.consts_bytes.insert(name, bytes);
            }
        } else if let Item::Struct(s) = item {
            let name = s.ident.to_string();
            if name == "Config" || name.ends_with("Config") {
                if let Fields::Named(named) = &s.fields {
                    let fields = named
                        .named
                        .iter()
                        .filter_map(|f: &Field| {
                            Some((f.ident.as_ref()?.to_string(), type_to_string(&f.ty)))
                        })
                        .collect();
                    info.structs.insert(name, fields);
                }
            }
        }
    }

    let mut struct_defaults: HashMap<String, HashMap<String, JsonVal>> = HashMap::new();
    for item in &file.items {
        if let Item::Impl(imp) = item {
            let self_ty = type_to_string(&imp.self_ty);
            if let Some((_, trait_path, _)) = &imp.trait_ {
                if path_last(trait_path).as_deref() == Some("Default") {
                    for impl_item in &imp.items {
                        if let ImplItem::Fn(func) = impl_item {
                            if func.sig.ident == "default" {
                                let mut map = HashMap::new();
                                collect_struct_default_fields(&func.block.stmts, &info, &mut map);
                                struct_defaults.insert(self_ty.clone(), map);
                            }
                        }
                    }
                }
            } else if self_ty == "Config" {
                for impl_item in &imp.items {
                    if let ImplItem::Fn(func) = impl_item {
                        if func.sig.ident == "initial_preset" {
                            collect_initial_preset(&func.block.stmts, &mut info);
                        }
                    }
                }
            }
        }
    }

    flatten_defaults(
        "Config",
        "",
        &info.structs,
        &struct_defaults,
        &mut info.defaults,
    );

    for item in &file.items {
        if let Item::Fn(func) = item {
            if func.sig.ident == "parse_v2" {
                collect_parse_v2_stmts(&func.block.stmts, &mut info);
            } else if func.sig.ident == "validate" {
                collect_validate_stmts(&func.block.stmts, &mut info);
            }
        }
    }

    info
}

fn flatten_defaults(
    struct_name: &str,
    prefix: &str,
    structs: &HashMap<String, Vec<(String, String)>>,
    struct_defaults: &HashMap<String, HashMap<String, JsonVal>>,
    out: &mut HashMap<String, JsonVal>,
) {
    let Some(fields) = structs.get(struct_name) else {
        return;
    };
    let explicit = struct_defaults.get(struct_name);

    for (field_name, ty) in fields {
        let path = if prefix.is_empty() {
            field_name.clone()
        } else {
            format!("{prefix}.{field_name}")
        };
        if structs.contains_key(ty) {
            flatten_defaults(ty, &path, structs, struct_defaults, out);
            continue;
        }
        if let Some(val) = explicit.and_then(|m| m.get(field_name)) {
            if let JsonVal::Array(arr) = val {
                if ty.starts_with('[') && ty.contains("VirtualKey") {
                    for (idx, item) in arr.iter().enumerate() {
                        out.insert(format!("{path}[{idx}]"), item.clone());
                    }
                    continue;
                }
            }
            out.insert(path, val.clone());
        } else {
            out.insert(path, zero_default_for_type(ty));
        }
    }
}

fn zero_default_for_type(ty: &str) -> JsonVal {
    if ty.starts_with("Option<") {
        JsonVal::Null
    } else if ty == "bool" {
        JsonVal::Bool(false)
    } else if ty == "String" {
        JsonVal::Str(String::new())
    } else if ty.starts_with("Vec<") {
        JsonVal::Array(Vec::new())
    } else if matches!(
        ty,
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
    ) {
        JsonVal::Int(0)
    } else {
        JsonVal::Null
    }
}

fn collect_struct_default_fields(
    stmts: &[Stmt],
    info: &SchemaInfo,
    out: &mut HashMap<String, JsonVal>,
) {
    for stmt in stmts {
        if let Stmt::Expr(Expr::Struct(es), _) = stmt {
            for field in &es.fields {
                if let Member::Named(ident) = &field.member {
                    if let Some(val) = eval_json_val(&field.expr, info) {
                        out.insert(ident.to_string(), val);
                    }
                }
            }
        }
    }
}

fn collect_initial_preset(stmts: &[Stmt], info: &mut SchemaInfo) {
    for stmt in stmts {
        if let Stmt::Expr(Expr::Assign(assign), _) = stmt {
            if let Some(rust_path) = extract_config_field_path(&assign.left, &HashMap::new()) {
                if let Some(val) = eval_json_val_basic(&assign.right, &info.consts_str) {
                    info.initial_values.insert(rust_path, val);
                }
            }
        }
    }
}

fn collect_parse_v2_stmts(stmts: &[Stmt], info: &mut SchemaInfo) {
    let mut section_by_parser: HashMap<String, String> = HashMap::new();
    collect_parse_v2_stmts_scoped(stmts, &mut section_by_parser, info);
}

fn collect_parse_v2_stmts_scoped(
    stmts: &[Stmt],
    section_by_parser: &mut HashMap<String, String>,
    info: &mut SchemaInfo,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Local(local) => {
                if let (Pat::Ident(pat_ident), Some(init)) = (&local.pat, &local.init) {
                    if let Expr::Call(call) = &*init.expr {
                        if expr_ends_with_path(&call.func, "Parser", "new") {
                            if let Some(sec) = call
                                .args
                                .first()
                                .and_then(|a| eval_str(a, &info.consts_str))
                            {
                                section_by_parser.insert(pat_ident.ident.to_string(), sec);
                            }
                        }
                    }
                }
            }
            Stmt::Expr(expr, _) => {
                visit_parse_v2_expr(expr, section_by_parser, info);
            }
            _ => {}
        }
    }
}

fn visit_parse_v2_expr(
    expr: &Expr,
    section_by_parser: &mut HashMap<String, String>,
    info: &mut SchemaInfo,
) {
    match expr {
        Expr::Block(b) => {
            let mut inner = section_by_parser.clone();
            collect_parse_v2_stmts_scoped(&b.block.stmts, &mut inner, info);
        }
        Expr::If(ei) => {
            let mut inner = section_by_parser.clone();
            collect_parse_v2_stmts_scoped(&ei.then_branch.stmts, &mut inner, info);
            if let Some((_, else_expr)) = &ei.else_branch {
                visit_parse_v2_expr(else_expr, section_by_parser, info);
            }
        }
        Expr::MethodCall(mc) => {
            if let Some(var) = ident_of_expr(&mc.receiver) {
                if let Some(sec) = section_by_parser.get(&var).cloned() {
                    let method = mc.method.to_string();
                    if let (Some(key_arg), Some(target_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let Some(key) = eval_str(key_arg, &info.consts_str) {
                            if let Some(rust_path) =
                                extract_config_field_path(target_arg, &HashMap::new())
                            {
                                let toml_path = format!("{sec}.{key}");
                                info.rust_to_toml
                                    .insert(rust_path.clone(), toml_path.clone());
                                info.toml_to_rust.insert(toml_path.clone(), rust_path);
                                if let Some(range) = range_for_parse_method(&method) {
                                    info.int_ranges.insert(toml_path, range);
                                }
                            }
                        }
                    }
                }
            }
        }
        Expr::ForLoop(fl) => {
            if let Some((start, end)) = extract_for_range(&fl.expr) {
                for stmt in &fl.body.stmts {
                    if let Stmt::Expr(Expr::MethodCall(mc), _) = stmt {
                        if let Some(var) = ident_of_expr(&mc.receiver) {
                            if let Some(sec) = section_by_parser.get(&var).cloned() {
                                if let (Some(key_prefix), Some(target_arg)) = (
                                    extract_format_prefix_in_block(&fl.body.stmts),
                                    mc.args.get(1),
                                ) {
                                    if let Some(base_rust) = extract_indexed_config_path(target_arg)
                                    {
                                        for idx in start..end {
                                            let key = format!("{key_prefix}{}", idx + 1);
                                            let toml_path = format!("{sec}.{key}");
                                            let rust_path = format!("{base_rust}[{idx}]");
                                            info.rust_to_toml
                                                .insert(rust_path.clone(), toml_path.clone());
                                            info.toml_to_rust.insert(toml_path, rust_path);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn range_for_parse_method(method: &str) -> Option<(Option<i64>, Option<i64>)> {
    match method {
        "opt_i8" => Some((Some(-128), Some(127))),
        "u8" => Some((Some(0), Some(255))),
        "u16" => Some((Some(0), Some(65535))),
        "u32" => Some((Some(0), Some(4_294_967_295))),
        _ => None,
    }
}

fn collect_validate_stmts(stmts: &[Stmt], info: &mut SchemaInfo) {
    let text = stmts_to_compact_text(stmts);
    if text.contains("is_valid_keychip") {
        if let Some(path) = info.rust_to_toml.get("server.keychip").cloned() {
            info.validations.insert(path, "keychip".to_owned());
        }
    }
    if text.contains("pcbid_serial") {
        if let Some(path) = info.rust_to_toml.get("advanced.pcbid_serial").cloned() {
            info.validations.insert(path, "pcbid_serial".to_owned());
        }
    }
    if text.contains("display . monitor < 0") || text.contains("display.monitor < 0") {
        if let Some(path) = info.rust_to_toml.get("display.monitor").cloned() {
            let entry = info.int_ranges.entry(path).or_insert((None, None));
            entry.0 = Some(0);
        }
    }
    if text.contains("ControllerMode :: Split") || text.contains("ControllerMode::Split") {
        if let Some(ctrl_path) = info.rust_to_toml.get("cabinet.controller").cloned() {
            for field in ["cabinet.chuniio32", "cabinet.chuniio64"] {
                if let Some(path) = info.rust_to_toml.get(field).cloned() {
                    info.required_when.insert(
                        path,
                        Condition {
                            path: ctrl_path.clone(),
                            equals: JsonVal::Str("split".to_owned()),
                        },
                    );
                }
            }
        }
    }
    for stmt in stmts {
        visit_validate_ranges(stmt, info);
    }
}

fn visit_validate_ranges(stmt: &Stmt, info: &mut SchemaInfo) {
    if let Stmt::Expr(Expr::If(ei), _) = stmt {
        let cond_text = expr_to_compact_text(&ei.cond);
        if cond_text.contains("max_tracks") {
            for inner in &ei.then_branch.stmts {
                if let Stmt::Expr(Expr::If(inner_if), _) = inner {
                    if let Some((lo, hi)) = find_inclusive_range_in_expr(&inner_if.cond) {
                        if let Some(path) = info.rust_to_toml.get("gameplay.max_tracks").cloned() {
                            info.int_ranges.insert(path, (Some(lo), Some(hi)));
                        }
                    }
                }
            }
        }
        if let Expr::Binary(bin) = &*ei.cond {
            if matches!(bin.op, BinOp::Gt(_)) {
                if let (Some(rust_path), Some(max_val)) = (
                    extract_config_field_path(&bin.left, &HashMap::new()),
                    eval_int(&bin.right),
                ) {
                    if let Some(toml_path) = info.rust_to_toml.get(&rust_path).cloned() {
                        let entry = info.int_ranges.entry(toml_path).or_insert((None, None));
                        entry.1 = Some(max_val);
                    }
                }
            }
        }
    }
}

fn extract_render(file: &syn::File, schema: &SchemaInfo) -> (String, Vec<SectionMeta>) {
    let mut header = String::new();
    let mut sections = Vec::new();

    for item in &file.items {
        if let Item::Const(c) = item {
            if c.ident == "HEADER" {
                if let Some(s) = eval_str(&c.expr, &schema.consts_str) {
                    header = s;
                }
            }
        }
    }

    for item in &file.items {
        if let Item::Fn(func) = item {
            if func.sig.ident == "render" {
                let mut pending_comment: Option<String> = None;
                collect_render_stmts(
                    &func.block.stmts,
                    false,
                    &mut pending_comment,
                    schema,
                    &mut sections,
                );
            }
        }
    }

    (header, sections)
}

fn collect_render_stmts(
    stmts: &[Stmt],
    in_subtable: bool,
    pending_comment: &mut Option<String>,
    schema: &SchemaInfo,
    sections: &mut Vec<SectionMeta>,
) {
    for stmt in stmts {
        if let Stmt::Expr(expr, _) = stmt {
            visit_render_expr(expr, in_subtable, pending_comment, schema, sections);
        }
    }
}

fn visit_render_expr(
    expr: &Expr,
    in_subtable: bool,
    pending_comment: &mut Option<String>,
    schema: &SchemaInfo,
    sections: &mut Vec<SectionMeta>,
) {
    match expr {
        Expr::If(ei) => {
            let cond = expr_to_compact_text(&ei.cond);
            if cond.contains("should_emit_subtable") {
                let mut sub_comment = None;
                collect_render_stmts(
                    &ei.then_branch.stmts,
                    true,
                    &mut sub_comment,
                    schema,
                    sections,
                );
            }
        }
        Expr::Match(em) => {
            // Aimedb 在 render.rs 中因 Mode 区分逻辑走独立 match 而非 w.opt_str
            let target = expr_to_compact_text(&em.expr);
            if target.contains("cfg . server . aimedb") || target.contains("cfg.server.aimedb") {
                if let Some(sec) = sections.last_mut() {
                    let comment = pending_comment.take();
                    let entry = build_entry(
                        &sec.id,
                        "Aimedb",
                        "string",
                        true,
                        false,
                        Some(JsonVal::Str(String::new())),
                        comment,
                        None,
                        None,
                        schema,
                    );
                    sec.entries.push(entry);
                }
            }
        }
        Expr::ForLoop(fl) => {
            if let Some((start, end)) = extract_for_range(&fl.expr) {
                for inner in &fl.body.stmts {
                    if let Stmt::Expr(Expr::MethodCall(mc), _) = inner {
                        if mc.method == "vk" {
                            if let (Some(sec_arg), Some(key_arg)) =
                                (mc.args.first(), mc.args.get(1))
                            {
                                if let (Some(sec_id), Some(prefix)) = (
                                    eval_str(sec_arg, &schema.consts_str),
                                    extract_format_prefix_expr(key_arg),
                                ) {
                                    if let Some(sec) = sections.last_mut() {
                                        if sec.id == sec_id {
                                            for idx in start..end {
                                                let key = format!("{prefix}{}", idx + 1);
                                                let entry = build_entry(
                                                    &sec.id, &key, "vk", false, false, None, None,
                                                    None, None, schema,
                                                );
                                                sec.entries.push(entry);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Expr::MethodCall(mc) => {
            if ident_of_expr(&mc.receiver).as_deref() != Some("w") {
                return;
            }
            let method = mc.method.to_string();
            match method.as_str() {
                "section" => {
                    *pending_comment = None;
                    if let (Some(name_arg), Some(comment_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let (Some(id), Some(comment)) = (
                            eval_str(name_arg, &schema.consts_str),
                            eval_str(comment_arg, &schema.consts_str),
                        ) {
                            sections.push(SectionMeta {
                                id,
                                comment,
                                subtable: in_subtable,
                                entries: Vec::new(),
                            });
                        }
                    }
                }
                "comment" => {
                    if let Some(arg) = mc.args.first() {
                        if let Some(text) = eval_str(arg, &schema.consts_str) {
                            *pending_comment = Some(text);
                        }
                    }
                }
                "always_str" | "str" | "bool" | "i32" | "i64" | "u32" | "str_vec" => {
                    if let (Some(sec_arg), Some(key_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let (Some(sec_id), Some(key)) = (
                            eval_str(sec_arg, &schema.consts_str),
                            eval_str(key_arg, &schema.consts_str),
                        ) {
                            let comment = mc
                                .args
                                .get(3)
                                .and_then(|a| eval_str(a, &schema.consts_str))
                                .filter(|s| !s.is_empty());
                            let comment_before = pending_comment.take();
                            let field_type =
                                infer_field_type(&sec_id, &key, &method, mc.args.get(2));
                            if let Some(sec) = sections.last_mut() {
                                if sec.id == sec_id {
                                    sec.entries.push(build_entry(
                                        &sec_id,
                                        &key,
                                        &field_type,
                                        false,
                                        method == "always_str",
                                        None,
                                        comment,
                                        comment_before,
                                        None,
                                        schema,
                                    ));
                                }
                            }
                        }
                    }
                }
                "opt_str" | "opt_i32" | "opt_i8" | "opt_vk" => {
                    if let (Some(sec_arg), Some(key_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let (Some(sec_id), Some(key)) = (
                            eval_str(sec_arg, &schema.consts_str),
                            eval_str(key_arg, &schema.consts_str),
                        ) {
                            let example = mc.args.get(3).and_then(|a| eval_json_val(a, schema));
                            let comment_before = pending_comment.take();
                            let field_type = match method.as_str() {
                                "opt_str" => "string",
                                "opt_i32" | "opt_i8" => "int",
                                "opt_vk" => "vk",
                                _ => "string",
                            };
                            if let Some(sec) = sections.last_mut() {
                                if sec.id == sec_id {
                                    sec.entries.push(build_entry(
                                        &sec_id,
                                        &key,
                                        field_type,
                                        true,
                                        false,
                                        example,
                                        None,
                                        comment_before,
                                        None,
                                        schema,
                                    ));
                                }
                            }
                        }
                    }
                }
                "opt_bool" => {
                    if let (Some(sec_arg), Some(key_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let (Some(sec_id), Some(key)) = (
                            eval_str(sec_arg, &schema.consts_str),
                            eval_str(key_arg, &schema.consts_str),
                        ) {
                            let comment_before = pending_comment.take();
                            let derived_rule = mc.args.get(3).and_then(extract_derived_rule);
                            if let Some(sec) = sections.last_mut() {
                                if sec.id == sec_id {
                                    sec.entries.push(build_entry(
                                        &sec_id,
                                        &key,
                                        "bool",
                                        true,
                                        false,
                                        None,
                                        None,
                                        comment_before,
                                        derived_rule,
                                        schema,
                                    ));
                                }
                            }
                        }
                    }
                }
                "vk" => {
                    if let (Some(sec_arg), Some(key_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let (Some(sec_id), Some(key)) = (
                            eval_str(sec_arg, &schema.consts_str),
                            eval_str(key_arg, &schema.consts_str),
                        ) {
                            let comment_before = pending_comment.take();
                            if let Some(sec) = sections.last_mut() {
                                if sec.id == sec_id {
                                    sec.entries.push(build_entry(
                                        &sec_id,
                                        &key,
                                        "vk",
                                        false,
                                        false,
                                        None,
                                        None,
                                        comment_before,
                                        None,
                                        schema,
                                    ));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn infer_field_type(sec_id: &str, key: &str, method: &str, value_expr: Option<&Expr>) -> String {
    if let Some(expr) = value_expr {
        let text = expr_to_compact_text(expr);
        if text.contains("aime") && text.contains("to_config_string") {
            return "aime_mode".to_owned();
        }
        if text.contains("controller") && text.contains("to_config_string") {
            return "controller_mode".to_owned();
        }
        if text.contains("mode") && text.contains("as_str") {
            return "enum".to_owned();
        }
    }
    match method {
        "bool" => "bool".to_owned(),
        "i32" | "i64" | "u32" => "int".to_owned(),
        "str_vec" => "string_array".to_owned(),
        _ => {
            if sec_id == "Cabinet" && key == "Mode" {
                "enum".to_owned()
            } else {
                "string".to_owned()
            }
        }
    }
}

fn extract_derived_rule(expr: &Expr) -> Option<String> {
    let text = expr_to_compact_text(expr);
    if text.contains("effective_vfd") {
        Some("sp_and_controller_not_native".to_owned())
    } else if text.contains("effective_led_output") {
        Some("led15093_or_slider".to_owned())
    } else if text.contains("effective_") {
        Some("controller_not_native".to_owned())
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn build_entry(
    section: &str,
    key: &str,
    field_type: &str,
    optional: bool,
    always_emit: bool,
    example: Option<JsonVal>,
    comment: Option<String>,
    comment_before: Option<String>,
    derived_rule: Option<String>,
    schema: &SchemaInfo,
) -> EntryMeta {
    let toml_path = format!("{section}.{key}");
    let rust_path = schema
        .toml_to_rust
        .get(&toml_path)
        .cloned()
        .unwrap_or_default();
    let default = schema
        .defaults
        .get(&rust_path)
        .cloned()
        .unwrap_or(if optional {
            JsonVal::Null
        } else {
            JsonVal::Str(String::new())
        });
    let initial_value = schema.initial_values.get(&rust_path).cloned();
    let (min, max) = schema
        .int_ranges
        .get(&toml_path)
        .copied()
        .unwrap_or((None, None));
    let validation = schema.validations.get(&toml_path).cloned();
    let required_when = schema.required_when.get(&toml_path).cloned();

    EntryMeta {
        key: key.to_owned(),
        field_type: field_type.to_owned(),
        optional,
        always_emit,
        default,
        initial_value,
        example,
        enable_default: None,
        min,
        max,
        widget: None,
        unit_zh: None,
        unit_en: None,
        validation,
        derived_rule,
        required_when,
        enabled_when: None,
        comment,
        comment_before,
        label_zh: None,
        label_en: None,
        placeholder_zh: None,
        options: Vec::new(),
    }
}

fn extract_gui_pages(
    model_ast: &syn::File,
    editor_ast: &syn::File,
    schema: &SchemaInfo,
    sections: &mut [SectionMeta],
) -> Vec<PageMeta> {
    let page_list = extract_page_enum(model_ast);
    let key_slot_map = extract_key_slot_map(editor_ast);
    let (timer_default, timer_unit) = extract_timer_row_defaults(editor_ast);

    let mut draw_methods: HashMap<String, &syn::ImplItemFn> = HashMap::new();
    let mut page_to_method: HashMap<String, String> = HashMap::new();

    for item in &editor_ast.items {
        if let Item::Impl(imp) = item {
            if type_to_string(&imp.self_ty) == "ConfigEditor" {
                for impl_item in &imp.items {
                    if let ImplItem::Fn(func) = impl_item {
                        let name = func.sig.ident.to_string();
                        if name == "draw_content" {
                            collect_page_dispatch(&func.block.stmts, &mut page_to_method);
                        } else if name.starts_with("draw_") {
                            draw_methods.insert(name, func);
                        }
                    }
                }
            }
        }
    }

    let mut entry_loc: HashMap<String, (usize, usize)> = HashMap::new();
    for (s_idx, sec) in sections.iter().enumerate() {
        for (e_idx, entry) in sec.entries.iter().enumerate() {
            entry_loc.insert(format!("{}.{}", sec.id, entry.key), (s_idx, e_idx));
        }
    }

    let mut pages = Vec::new();
    let mut covered_sections: HashSet<String> = HashSet::new();

    for (variant, label_zh) in page_list {
        let page_id = to_snake_case(&variant);
        let mut cards = Vec::new();
        if let Some(method_name) = page_to_method.get(&variant) {
            if let Some(func) = draw_methods.get(method_name) {
                let mut ctx = GuiScanCtx {
                    schema,
                    key_slot_map: &key_slot_map,
                    entry_loc: &entry_loc,
                    sections,
                    aliases: HashMap::new(),
                    timer_default,
                    timer_unit: timer_unit.as_deref(),
                    cards: Vec::new(),
                };
                ctx.scan_stmts(&func.block.stmts, None, None);
                cards = ctx.cards;
            }
        }

        for card in &cards {
            for field in &card.fields {
                if let Some((sec_name, _)) = field.rsplit_once('.') {
                    covered_sections.insert(sec_name.to_owned());
                }
            }
        }

        pages.push(PageMeta {
            id: page_id,
            label_zh,
            cards,
        });
    }

    // GUI 未展开的 Advanced.* 子表挂到高级页底部折叠，避免用户丢失底层配置入口
    let adv_idx = pages
        .iter()
        .position(|p| p.id == "advanced")
        .or_else(|| (!pages.is_empty()).then_some(pages.len() - 1));
    if let Some(idx) = adv_idx {
        let adv_page = &mut pages[idx];
        for sec in sections.iter() {
            if sec.subtable && !covered_sections.contains(&sec.id) {
                adv_page.cards.push(CardMeta {
                    title_zh: Some(sec.comment.clone()),
                    collapsible: true,
                    section: Some(sec.id.clone()),
                    fields: Vec::new(),
                });
            }
        }
    }

    pages
}

fn extract_page_enum(file: &syn::File) -> Vec<(String, String)> {
    let mut order: Vec<String> = Vec::new();
    let mut labels: HashMap<String, String> = HashMap::new();

    for item in &file.items {
        if let Item::Impl(imp) = item {
            if type_to_string(&imp.self_ty) != "Page" {
                continue;
            }
            for impl_item in &imp.items {
                match impl_item {
                    ImplItem::Const(c) if c.ident == "ALL" => {
                        if let Expr::Array(arr) = &c.expr {
                            for elem in &arr.elems {
                                if let Some(v) = last_path_segment(elem) {
                                    order.push(v);
                                }
                            }
                        }
                    }
                    ImplItem::Fn(func) if func.sig.ident == "label" => {
                        for stmt in &func.block.stmts {
                            if let Stmt::Expr(Expr::Match(m), _) = stmt {
                                for arm in &m.arms {
                                    if let (Some(variant), Some(label)) = (
                                        pat_last_ident(&arm.pat),
                                        eval_str(&arm.body, &HashMap::new()),
                                    ) {
                                        labels.insert(variant, label);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    order
        .into_iter()
        .map(|variant| {
            let label = labels
                .get(&variant)
                .cloned()
                .unwrap_or_else(|| variant.clone());
            (variant, label)
        })
        .collect()
}

fn extract_key_slot_map(file: &syn::File) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for item in &file.items {
        if let Item::Impl(imp) = item {
            if type_to_string(&imp.self_ty) != "ConfigEditor" {
                continue;
            }
            for impl_item in &imp.items {
                if let ImplItem::Fn(func) = impl_item {
                    if func.sig.ident == "set_key" {
                        for stmt in &func.block.stmts {
                            if let Stmt::Expr(Expr::Match(m), _) = stmt {
                                for arm in &m.arms {
                                    if let Some(slot) = pat_last_ident(&arm.pat) {
                                        if let Some(path) =
                                            find_first_config_assign_target(&arm.body)
                                        {
                                            map.insert(slot, path);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    map
}

fn extract_timer_row_defaults(file: &syn::File) -> (i64, Option<String>) {
    let mut default_val = 60i64;
    let mut unit = None;
    for item in &file.items {
        if let Item::Fn(func) = item {
            if func.sig.ident == "timer_row" {
                let text = stmts_to_compact_text(&func.block.stmts);
                if let Some(idx) = text.find("then_some(") {
                    let rest = &text[idx + 10..];
                    if let Some(end) = rest.find(')') {
                        if let Ok(n) = rest[..end].trim().parse::<i64>() {
                            default_val = n;
                        }
                    }
                }
                if text.contains("ui . label (\"秒\")") || text.contains("ui.label(\"秒\")") {
                    unit = Some("秒".to_owned());
                }
            }
        }
    }
    (default_val, unit)
}

fn collect_page_dispatch(stmts: &[Stmt], out: &mut HashMap<String, String>) {
    for stmt in stmts {
        if let Stmt::Expr(expr, _) = stmt {
            visit_for_page_match(expr, out);
        } else if let Stmt::Local(local) = stmt {
            if let Some(init) = &local.init {
                visit_for_page_match(&init.expr, out);
            }
        }
    }
}

fn visit_for_page_match(expr: &Expr, out: &mut HashMap<String, String>) {
    match expr {
        Expr::Match(m) => {
            if expr_to_compact_text(&m.expr).contains("self . page")
                || expr_to_compact_text(&m.expr).contains("self.page")
            {
                for arm in &m.arms {
                    if let (Some(variant), Expr::MethodCall(mc)) =
                        (pat_last_ident(&arm.pat), &*arm.body)
                    {
                        out.insert(variant, mc.method.to_string());
                    }
                }
            }
        }
        Expr::MethodCall(mc) => {
            visit_for_page_match(&mc.receiver, out);
            for arg in &mc.args {
                visit_for_page_match(arg, out);
            }
        }
        Expr::Call(c) => {
            for arg in &c.args {
                visit_for_page_match(arg, out);
            }
        }
        Expr::Closure(cl) => visit_for_page_match(&cl.body, out),
        Expr::Block(b) => collect_page_dispatch(&b.block.stmts, out),
        Expr::Field(f) => visit_for_page_match(&f.base, out),
        _ => {}
    }
}

struct GuiScanCtx<'a> {
    schema: &'a SchemaInfo,
    key_slot_map: &'a HashMap<String, String>,
    entry_loc: &'a HashMap<String, (usize, usize)>,
    sections: &'a mut [SectionMeta],
    aliases: HashMap<String, String>,
    timer_default: i64,
    timer_unit: Option<&'a str>,
    cards: Vec<CardMeta>,
}

impl<'a> GuiScanCtx<'a> {
    fn scan_stmts(
        &mut self,
        stmts: &[Stmt],
        mut card_idx: Option<usize>,
        enabled_when: Option<Condition>,
    ) {
        let mut pending_label: Option<String> = None;

        for stmt in stmts {
            match stmt {
                Stmt::Local(local) => {
                    if let (Pat::Ident(pi), Some(init)) = (&local.pat, &local.init) {
                        if let Some(cfg_prefix) =
                            extract_config_field_path(&init.expr, &self.aliases)
                        {
                            self.aliases.insert(pi.ident.to_string(), cfg_prefix);
                            continue;
                        }
                        self.scan_expr_for_controls(
                            &init.expr,
                            card_idx,
                            &enabled_when,
                            &mut pending_label,
                        );
                    }
                }
                Stmt::Expr(expr, _) => {
                    self.scan_top_expr(expr, &mut card_idx, &enabled_when, &mut pending_label);
                }
                _ => {}
            }
        }
    }

    fn scan_top_expr(
        &mut self,
        expr: &Expr,
        card_idx: &mut Option<usize>,
        enabled_when: &Option<Condition>,
        pending_label: &mut Option<String>,
    ) {
        match expr {
            Expr::Call(call) => {
                let fn_name = last_path_segment(&call.func).unwrap_or_default();
                match fn_name.as_str() {
                    "section_card" => {
                        let title = call.args.get(1).and_then(extract_option_str);
                        let new_idx = self.cards.len();
                        self.cards.push(CardMeta {
                            title_zh: title,
                            collapsible: false,
                            section: None,
                            fields: Vec::new(),
                        });
                        if let Some(Expr::Closure(cl)) = call.args.get(2) {
                            if let Expr::Block(b) = &*cl.body {
                                self.scan_stmts(
                                    &b.block.stmts,
                                    Some(new_idx),
                                    enabled_when.clone(),
                                );
                            }
                        }
                        return;
                    }
                    "tristate_row" => {
                        let label = call.args.get(1).and_then(|a| eval_str(a, &HashMap::new()));
                        if let Some(rust_path) = call
                            .args
                            .get(3)
                            .and_then(|a| extract_config_field_path(a, &self.aliases))
                        {
                            self.record_field(
                                *card_idx,
                                &rust_path,
                                label,
                                None,
                                enabled_when,
                                None,
                                None,
                            );
                        }
                        return;
                    }
                    "timer_row" => {
                        let label = call.args.get(1).and_then(|a| eval_str(a, &HashMap::new()));
                        if let Some(rust_path) = call
                            .args
                            .get(2)
                            .and_then(|a| extract_config_field_path(a, &self.aliases))
                        {
                            if let Some(toml_path) = self.schema.rust_to_toml.get(&rust_path) {
                                if let Some(&(s_idx, e_idx)) = self.entry_loc.get(toml_path) {
                                    let entry = &mut self.sections[s_idx].entries[e_idx];
                                    entry.enable_default = Some(JsonVal::Int(self.timer_default));
                                    if let Some(u) = self.timer_unit {
                                        entry.unit_zh = Some(u.to_owned());
                                        entry.unit_en = Some("s".to_owned());
                                    }
                                }
                            }
                            self.record_field(
                                *card_idx,
                                &rust_path,
                                label,
                                None,
                                enabled_when,
                                None,
                                None,
                            );
                        }
                        return;
                    }
                    _ => {}
                }
            }
            Expr::MethodCall(mc) => {
                let method = mc.method.to_string();
                if method == "end_row" {
                    *pending_label = None;
                    return;
                }
                if method == "label" {
                    if let Some(text) = mc.args.first().and_then(|a| eval_str(a, &HashMap::new())) {
                        *pending_label = Some(text);
                        return;
                    }
                }
                if method == "key_row" {
                    let label = mc.args.get(1).and_then(|a| eval_str(a, &HashMap::new()));
                    if let Some(slot) = mc.args.get(2).and_then(last_path_segment) {
                        if let Some(rust_path) = self.key_slot_map.get(&slot).cloned() {
                            self.record_field(
                                *card_idx,
                                &rust_path,
                                label,
                                None,
                                enabled_when,
                                None,
                                None,
                            );
                        }
                    }
                    return;
                }
                if method == "add_enabled_ui" {
                    let next_cond = mc
                        .args
                        .first()
                        .and_then(|a| extract_config_field_path(a, &self.aliases))
                        .and_then(|rp| self.schema.rust_to_toml.get(&rp).cloned())
                        .map(|path| Condition {
                            path,
                            equals: JsonVal::Bool(true),
                        })
                        .or_else(|| enabled_when.clone());
                    if let Some(Expr::Closure(cl)) = mc.args.get(1) {
                        if let Expr::Block(b) = &*cl.body {
                            self.scan_stmts(&b.block.stmts, *card_idx, next_cond);
                        }
                    }
                    return;
                }
                if method == "show" || method == "show_ui" || method == "horizontal" {
                    if let Some(Expr::Closure(cl)) = mc.args.last() {
                        if let Expr::Block(b) = &*cl.body {
                            if self.try_handle_combo_or_horizontal(
                                &b.block.stmts,
                                *card_idx,
                                enabled_when,
                                pending_label,
                            ) {
                                return;
                            }
                            self.scan_stmts(&b.block.stmts, *card_idx, enabled_when.clone());
                        }
                    }
                    return;
                }
            }
            Expr::Binary(bin) => {
                // checkbox / tristate_row / timer_row 通过 `changed |= ...` 累加状态，需继续下钻右侧调用
                self.scan_top_expr(&bin.right, card_idx, enabled_when, pending_label);
                return;
            }
            Expr::If(ei) => {
                // 带临时输入缓冲的字段在 changed() 分支里才回写到 loaded.config，需从分支目标反查字段
                if let Some(rust_path) =
                    find_first_config_assign_target_in_stmts(&ei.then_branch.stmts, &self.aliases)
                {
                    let hint = find_hint_text_in_expr(&ei.cond);
                    let enable_def = find_then_some_int_in_stmts(&ei.then_branch.stmts);
                    self.record_field(
                        *card_idx,
                        &rust_path,
                        pending_label.take(),
                        hint,
                        enabled_when,
                        enable_def,
                        None,
                    );
                    return;
                }
                if let Expr::Let(el) = &*ei.cond {
                    if let Some(rust_path) = extract_config_field_path(&el.expr, &self.aliases) {
                        let range = find_range_in_stmts(&ei.then_branch.stmts);
                        if let Some((lo, hi)) = range {
                            if let Some(toml_path) = self.schema.rust_to_toml.get(&rust_path) {
                                if let Some(&(s_idx, e_idx)) = self.entry_loc.get(toml_path) {
                                    self.sections[s_idx].entries[e_idx].min = Some(lo);
                                    self.sections[s_idx].entries[e_idx].max = Some(hi);
                                }
                            }
                        }
                        self.record_field(
                            *card_idx,
                            &rust_path,
                            pending_label.take(),
                            None,
                            enabled_when,
                            None,
                            None,
                        );
                        return;
                    }
                }
                let cond_txt = expr_to_compact_text(&ei.cond);
                if cond_txt.contains("env . monitors") || cond_txt.contains("env.monitors") {
                    if let Some(rust_path) =
                        find_first_mut_config_ref_in_stmts(&ei.then_branch.stmts, &self.aliases)
                    {
                        self.record_field(
                            *card_idx,
                            &rust_path,
                            pending_label.take(),
                            None,
                            enabled_when,
                            None,
                            Some("monitor".to_owned()),
                        );
                        return;
                    }
                }
            }
            _ => {}
        }

        self.scan_expr_for_controls(expr, *card_idx, enabled_when, pending_label);
    }

    fn try_handle_combo_or_horizontal(
        &mut self,
        stmts: &[Stmt],
        card_idx: Option<usize>,
        enabled_when: &Option<Condition>,
        pending_label: &mut Option<String>,
    ) -> bool {
        let mut options = Vec::new();
        let mut enum_rust_path: Option<String> = None;
        for stmt in stmts {
            let expr = match stmt {
                Stmt::Expr(e, _) => e,
                _ => continue,
            };
            let call_expr = match expr {
                Expr::Binary(b) => &*b.right,
                other => other,
            };
            if let Some((rp, val_variant, opt_label)) =
                extract_selectable_value(call_expr, &self.aliases)
            {
                enum_rust_path = Some(rp);
                options.push(OptionMeta {
                    value: val_variant.to_uppercase(),
                    label_zh: opt_label,
                });
            }
        }
        if let Some(rp) = enum_rust_path {
            if let Some(toml_path) = self.schema.rust_to_toml.get(&rp) {
                if let Some(&(s_idx, e_idx)) = self.entry_loc.get(toml_path) {
                    self.sections[s_idx].entries[e_idx].options = options;
                }
            }
            self.record_field(
                card_idx,
                &rp,
                pending_label.take(),
                None,
                enabled_when,
                None,
                None,
            );
            return true;
        }

        let has_inner_label = stmts
            .iter()
            .any(|s| matches!(s, Stmt::Expr(Expr::MethodCall(mc), _) if mc.method == "label"));
        if has_inner_label
            || stmts
                .iter()
                .any(|s| stmts_to_compact_text(std::slice::from_ref(s)).contains("then_some"))
        {
            let mut local_label = pending_label.take();
            for stmt in stmts {
                let mut c = card_idx;
                match stmt {
                    Stmt::Expr(e, _) => {
                        self.scan_top_expr(e, &mut c, enabled_when, &mut local_label)
                    }
                    Stmt::Local(l) => {
                        if let Some(init) = &l.init {
                            self.scan_expr_for_controls(
                                &init.expr,
                                card_idx,
                                enabled_when,
                                &mut local_label,
                            );
                        }
                    }
                    _ => {}
                }
            }
            return true;
        }

        false
    }

    fn scan_expr_for_controls(
        &mut self,
        expr: &Expr,
        card_idx: Option<usize>,
        enabled_when: &Option<Condition>,
        pending_label: &mut Option<String>,
    ) {
        match expr {
            Expr::Match(m) => {
                if let Some(rp) = extract_config_field_path(&m.expr, &self.aliases) {
                    if matches!(rp.as_str(), "cabinet.aime" | "cabinet.controller") {
                        let card_title = card_idx.and_then(|idx| self.cards[idx].title_zh.clone());
                        self.record_field(
                            card_idx,
                            &rp,
                            card_title,
                            None,
                            enabled_when,
                            None,
                            None,
                        );
                    }
                }
            }
            Expr::MethodCall(mc) => {
                if mc.method == "checkbox" {
                    if let (Some(target), Some(label_arg)) = (mc.args.first(), mc.args.get(1)) {
                        if let Some(rp) = extract_config_field_path(target, &self.aliases) {
                            let label = eval_str(label_arg, &HashMap::new());
                            self.record_field(card_idx, &rp, label, None, enabled_when, None, None);
                            return;
                        }
                    }
                }
                if mc.method == "add" {
                    if let Some(arg) = mc.args.first() {
                        if let Some((rp, hint)) = extract_text_input_target(arg, &self.aliases) {
                            self.record_field(
                                card_idx,
                                &rp,
                                pending_label.take(),
                                hint,
                                enabled_when,
                                None,
                                None,
                            );
                            return;
                        }
                    }
                }
                self.scan_expr_for_controls(&mc.receiver, card_idx, enabled_when, pending_label);
                for arg in &mc.args {
                    self.scan_expr_for_controls(arg, card_idx, enabled_when, pending_label);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_field(
        &mut self,
        card_idx: Option<usize>,
        rust_path: &str,
        label_zh: Option<String>,
        placeholder_zh: Option<String>,
        enabled_when: &Option<Condition>,
        enable_default: Option<JsonVal>,
        widget: Option<String>,
    ) {
        let Some(toml_path) = self.schema.rust_to_toml.get(rust_path).cloned() else {
            return;
        };
        if let Some(&(s_idx, e_idx)) = self.entry_loc.get(&toml_path) {
            let entry = &mut self.sections[s_idx].entries[e_idx];
            if let Some(l) = label_zh {
                entry.label_zh = Some(l);
            }
            if let Some(p) = placeholder_zh {
                entry.placeholder_zh = Some(p);
            }
            if let Some(cond) = enabled_when {
                entry.enabled_when = Some(cond.clone());
            }
            if let Some(ed) = enable_default {
                entry.enable_default = Some(ed);
            }
            if let Some(w) = widget {
                entry.widget = Some(w);
            }
        }
        if let Some(idx) = card_idx {
            let card = &mut self.cards[idx];
            if !card.fields.contains(&toml_path) {
                card.fields.push(toml_path);
            }
        }
    }
}

fn fallback_pages(sections: &[SectionMeta]) -> Vec<PageMeta> {
    sections
        .iter()
        .filter(|s| !s.subtable)
        .map(|s| PageMeta {
            id: to_snake_case(&s.id),
            label_zh: s.comment.clone(),
            cards: vec![CardMeta {
                title_zh: None,
                collapsible: false,
                section: None,
                fields: s
                    .entries
                    .iter()
                    .map(|e| format!("{}.{}", s.id, e.key))
                    .collect(),
            }],
        })
        .collect()
}

fn render_meta_json(
    config_version: i64,
    example_keychip: &str,
    header: &str,
    sections: &[SectionMeta],
    pages: &[PageMeta],
) -> String {
    let mut out = String::with_capacity(24 * 1024);
    out.push_str("{\n");
    let _ = writeln!(out, "  \"schemaVersion\": 2,");
    let _ = writeln!(out, "  \"configVersion\": {config_version},");
    let _ = writeln!(out, "  \"exampleKeychip\": {},", json_str(example_keychip));
    let _ = writeln!(out, "  \"header\": {},", json_str(header));

    out.push_str("  \"sections\": [\n");
    for (s_idx, sec) in sections.iter().enumerate() {
        out.push_str("    {\n");
        let _ = writeln!(out, "      \"id\": {},", json_str(&sec.id));
        let _ = writeln!(out, "      \"comment\": {},", json_str(&sec.comment));
        let _ = writeln!(out, "      \"subtable\": {},", sec.subtable);
        out.push_str("      \"entries\": [\n");
        for (e_idx, e) in sec.entries.iter().enumerate() {
            out.push_str("        {");
            let mut props: Vec<String> = Vec::new();
            props.push(format!("\"key\": {}", json_str(&e.key)));
            props.push(format!("\"type\": {}", json_str(&e.field_type)));
            if e.optional {
                props.push("\"optional\": true".to_owned());
            }
            if e.always_emit {
                props.push("\"alwaysEmit\": true".to_owned());
            }
            props.push(format!("\"default\": {}", json_val(&e.default)));
            if let Some(init) = &e.initial_value {
                props.push(format!("\"initialValue\": {}", json_val(init)));
            }
            if let Some(ex) = &e.example {
                props.push(format!("\"example\": {}", json_val(ex)));
            }
            if let Some(ed) = &e.enable_default {
                props.push(format!("\"enableDefault\": {}", json_val(ed)));
            }
            if let Some(min) = e.min {
                props.push(format!("\"min\": {min}"));
            }
            if let Some(max) = e.max {
                props.push(format!("\"max\": {max}"));
            }
            if let Some(w) = &e.widget {
                props.push(format!("\"widget\": {}", json_str(w)));
            }
            if let Some(u_zh) = &e.unit_zh {
                let u_en = e.unit_en.as_deref().unwrap_or(u_zh);
                props.push(format!(
                    "\"unit\": {{\"zh\": {}, \"en\": {}}}",
                    json_str(u_zh),
                    json_str(u_en)
                ));
            }
            if let Some(val) = &e.validation {
                props.push(format!("\"validation\": {}", json_str(val)));
            }
            if let Some(dr) = &e.derived_rule {
                props.push(format!("\"derivedRule\": {}", json_str(dr)));
            }
            if let Some(rw) = &e.required_when {
                props.push(format!(
                    "\"requiredWhen\": {{\"path\": {}, \"equals\": {}}}",
                    json_str(&rw.path),
                    json_val(&rw.equals)
                ));
            }
            if let Some(ew) = &e.enabled_when {
                props.push(format!(
                    "\"enabledWhen\": {{\"path\": {}, \"equals\": {}}}",
                    json_str(&ew.path),
                    json_val(&ew.equals)
                ));
            }
            if let Some(c) = &e.comment {
                props.push(format!("\"comment\": {}", json_str(c)));
            }
            if let Some(cb) = &e.comment_before {
                props.push(format!("\"commentBefore\": {}", json_str(cb)));
            }
            let zh = e.label_zh.as_deref().unwrap_or(&e.key);
            let en = e.label_en.as_deref().unwrap_or(&e.key);
            props.push(format!(
                "\"label\": {{\"zh\": {}, \"en\": {}}}",
                json_str(zh),
                json_str(en)
            ));
            if let Some(ph) = &e.placeholder_zh {
                props.push(format!(
                    "\"placeholder\": {{\"zh\": {}, \"en\": {}}}",
                    json_str(ph),
                    json_str(ph)
                ));
            }
            if !e.options.is_empty() {
                let opts: Vec<String> = e
                    .options
                    .iter()
                    .map(|o| {
                        format!(
                            "{{\"value\": {}, \"label\": {{\"zh\": {}, \"en\": {}}}}}",
                            json_str(&o.value),
                            json_str(&o.label_zh),
                            json_str(&o.label_zh)
                        )
                    })
                    .collect();
                props.push(format!("\"options\": [{}]", opts.join(", ")));
            }
            out.push_str(&props.join(", "));
            out.push('}');
            if e_idx + 1 < sec.entries.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ]\n");
        out.push_str("    }");
        if s_idx + 1 < sections.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"pages\": [\n");
    for (p_idx, page) in pages.iter().enumerate() {
        out.push_str("    {\n");
        let _ = writeln!(out, "      \"id\": {},", json_str(&page.id));
        let _ = writeln!(
            out,
            "      \"label\": {{\"zh\": {}, \"en\": {}}},",
            json_str(&page.label_zh),
            json_str(&page.label_zh)
        );
        out.push_str("      \"cards\": [\n");
        for (c_idx, card) in page.cards.iter().enumerate() {
            out.push_str("        {");
            let mut props: Vec<String> = Vec::new();
            if let Some(title) = &card.title_zh {
                props.push(format!(
                    "\"title\": {{\"zh\": {}, \"en\": {}}}",
                    json_str(title),
                    json_str(title)
                ));
            }
            if card.collapsible {
                props.push("\"collapsible\": true".to_owned());
            }
            if let Some(sec) = &card.section {
                props.push(format!("\"section\": {}", json_str(sec)));
            }
            if !card.fields.is_empty() {
                let fields: Vec<String> = card.fields.iter().map(|f| json_str(f)).collect();
                props.push(format!("\"fields\": [{}]", fields.join(", ")));
            }
            out.push_str(&props.join(", "));
            out.push('}');
            if c_idx + 1 < page.cards.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ]\n");
        out.push_str("    }");
        if p_idx + 1 < pages.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn json_val(v: &JsonVal) -> String {
    match v {
        JsonVal::Null => "null".to_owned(),
        JsonVal::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        JsonVal::Int(n) => n.to_string(),
        JsonVal::Str(s) => json_str(s),
        JsonVal::Array(arr) => {
            let items: Vec<String> = arr.iter().map(json_val).collect();
            format!("[{}]", items.join(", "))
        }
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn eval_json_val(expr: &Expr, info: &SchemaInfo) -> Option<JsonVal> {
    if let Expr::MethodCall(mc) = expr {
        if mc.method == "map" {
            if let Some(name) = ident_of_expr(&mc.receiver) {
                if let Some(bytes) = info.consts_bytes.get(&name) {
                    return Some(JsonVal::Array(
                        bytes
                            .iter()
                            .map(|&b| JsonVal::Str(format_vk_byte(b)))
                            .collect(),
                    ));
                }
            }
        }
    }
    eval_json_val_basic(expr, &info.consts_str)
}

fn eval_json_val_basic(expr: &Expr, consts: &HashMap<String, String>) -> Option<JsonVal> {
    match expr {
        Expr::Lit(ExprLit { lit, .. }) => match lit {
            Lit::Str(s) => Some(JsonVal::Str(s.value())),
            Lit::Bool(b) => Some(JsonVal::Bool(b.value())),
            Lit::Int(i) => i.base10_parse::<i64>().ok().map(JsonVal::Int),
            _ => None,
        },
        Expr::Unary(ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => eval_int(expr).map(|v| JsonVal::Int(-v)),
        Expr::Path(ep) => {
            let full = path_joined(&ep.path);
            if full == "None" {
                return Some(JsonVal::Null);
            }
            if let Some(s) = consts.get(&full) {
                return Some(JsonVal::Str(s.clone()));
            }
            match full.as_str() {
                "CabinetMode::Sp" => Some(JsonVal::Str("SP".to_owned())),
                "CabinetMode::Cvt" => Some(JsonVal::Str("CVT".to_owned())),
                "AimeMode::Com" => Some(JsonVal::Str("com".to_owned())),
                "ControllerMode::Keyboard" => Some(JsonVal::Str("keyboard".to_owned())),
                "ControllerMode::Native" => Some(JsonVal::Str("native".to_owned())),
                "ControllerMode::Split" => Some(JsonVal::Str("split".to_owned())),
                _ => None,
            }
        }
        Expr::Call(ExprCall { func, args, .. }) => {
            let fn_path = match &**func {
                Expr::Path(p) => path_joined(&p.path),
                _ => String::new(),
            };
            match fn_path.as_str() {
                "String::new" => Some(JsonVal::Str(String::new())),
                "Some" => args.first().and_then(|a| eval_json_val_basic(a, consts)),
                "VirtualKey::new" => args
                    .first()
                    .and_then(eval_int)
                    .and_then(|v| u8::try_from(v).ok())
                    .map(|b| JsonVal::Str(format_vk_byte(b))),
                _ => None,
            }
        }
        Expr::MethodCall(mc) => {
            if matches!(mc.method.to_string().as_str(), "to_owned" | "to_string") {
                return eval_json_val_basic(&mc.receiver, consts);
            }
            None
        }
        Expr::Macro(ExprMacro { mac, .. }) => {
            if path_last(&mac.path).as_deref() == Some("vec") {
                let inner: syn::Result<syn::punctuated::Punctuated<Expr, syn::Token![,]>> =
                    mac.parse_body_with(syn::punctuated::Punctuated::parse_terminated);
                if let Ok(items) = inner {
                    let vals = items
                        .iter()
                        .filter_map(|e| eval_json_val_basic(e, consts))
                        .collect();
                    return Some(JsonVal::Array(vals));
                }
            }
            None
        }
        _ => None,
    }
}

fn eval_str(expr: &Expr, consts: &HashMap<String, String>) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some(s.value()),
        Expr::Path(ep) => consts.get(&path_joined(&ep.path)).cloned(),
        Expr::Reference(r) => eval_str(&r.expr, consts),
        Expr::MethodCall(mc)
            if matches!(mc.method.to_string().as_str(), "to_owned" | "to_string") =>
        {
            eval_str(&mc.receiver, consts)
        }
        Expr::Macro(ExprMacro { mac, .. }) if path_last(&mac.path).as_deref() == Some("format") => {
            let args: syn::Result<syn::punctuated::Punctuated<Expr, syn::Token![,]>> =
                mac.parse_body_with(syn::punctuated::Punctuated::parse_terminated);
            if let Ok(list) = args {
                if let Some(fmt_str) = list.first().and_then(|e| eval_str(e, consts)) {
                    let mut result = fmt_str;
                    for (k, v) in consts {
                        result = result.replace(&format!("{{{k}}}"), v);
                    }
                    return Some(result);
                }
            }
            None
        }
        _ => None,
    }
}

fn eval_byte_string(expr: &Expr) -> Option<Vec<u8>> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::ByteStr(bs),
            ..
        }) => Some(bs.value()),
        Expr::Unary(ExprUnary {
            op: UnOp::Deref(_),
            expr,
            ..
        }) => eval_byte_string(expr),
        _ => None,
    }
}

fn eval_int(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Int(i), ..
        }) => i.base10_parse::<i64>().ok(),
        Expr::Unary(ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => eval_int(expr).map(|v| -v),
        _ => None,
    }
}

fn format_vk_byte(code: u8) -> String {
    match code {
        0x08 => "Backspace".to_owned(),
        0x09 => "Tab".to_owned(),
        0x0D => "Enter".to_owned(),
        0x10 => "Shift".to_owned(),
        0x11 => "Ctrl".to_owned(),
        0x12 => "Alt".to_owned(),
        0x13 => "Pause".to_owned(),
        0x14 => "CapsLock".to_owned(),
        0x1B => "Esc".to_owned(),
        0x20 => "Space".to_owned(),
        0x21 => "PageUp".to_owned(),
        0x22 => "PageDown".to_owned(),
        0x23 => "End".to_owned(),
        0x24 => "Home".to_owned(),
        0x25 => "Left".to_owned(),
        0x26 => "Up".to_owned(),
        0x27 => "Right".to_owned(),
        0x28 => "Down".to_owned(),
        0x2D => "Insert".to_owned(),
        0x2E => "Delete".to_owned(),
        0x31..=0x39 | 0x41..=0x5A => char::from(code).to_string(),
        0x70..=0x87 => format!("F{}", code - 0x70 + 1),
        _ => format!("0x{code:02X}"),
    }
}

fn extract_config_field_path(expr: &Expr, aliases: &HashMap<String, String>) -> Option<String> {
    match expr {
        Expr::Reference(r) => extract_config_field_path(&r.expr, aliases),
        Expr::MethodCall(mc)
            if matches!(
                mc.method.to_string().as_str(),
                "as_mut" | "as_deref" | "as_str"
            ) =>
        {
            extract_config_field_path(&mc.receiver, aliases)
        }
        Expr::Field(_) => {
            let mut parts = Vec::new();
            let mut cur = expr;
            while let Expr::Field(f) = cur {
                if let Member::Named(ident) = &f.member {
                    parts.push(ident.to_string());
                } else {
                    return None;
                }
                cur = &f.base;
            }
            if let Some(root) = ident_of_expr(cur) {
                parts.push(root);
            }
            parts.reverse();
            normalize_config_parts(&parts, aliases)
        }
        _ => None,
    }
}

fn normalize_config_parts(parts: &[String], aliases: &HashMap<String, String>) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    if let Some(prefix) = aliases.get(&parts[0]) {
        if parts.len() == 1 {
            return Some(prefix.clone());
        }
        return Some(format!("{prefix}.{}", parts[1..].join(".")));
    }
    let stripped: &[String] =
        if parts.len() >= 4 && parts[0] == "self" && parts[1] == "loaded" && parts[2] == "config" {
            &parts[3..]
        } else if parts.len() >= 2 && matches!(parts[0].as_str(), "cfg" | "config") {
            &parts[1..]
        } else {
            return None;
        };
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.join("."))
    }
}

fn extract_indexed_config_path(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Reference(r) => extract_indexed_config_path(&r.expr),
        Expr::Index(idx) => extract_config_field_path(&idx.expr, &HashMap::new()),
        _ => None,
    }
}

fn extract_for_range(expr: &Expr) -> Option<(usize, usize)> {
    if let Expr::Range(r) = expr {
        let start = r.start.as_deref().and_then(eval_int)? as usize;
        let end = r.end.as_deref().and_then(eval_int)? as usize;
        return Some((start, end));
    }
    None
}

fn extract_format_prefix_in_block(stmts: &[Stmt]) -> Option<String> {
    for stmt in stmts {
        if let Stmt::Local(local) = stmt {
            if let Some(init) = &local.init {
                if let Some(p) = extract_format_prefix_expr(&init.expr) {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn extract_format_prefix_expr(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Reference(r) => extract_format_prefix_expr(&r.expr),
        Expr::Macro(ExprMacro { mac, .. }) if path_last(&mac.path).as_deref() == Some("format") => {
            let args: syn::Result<syn::punctuated::Punctuated<Expr, syn::Token![,]>> =
                mac.parse_body_with(syn::punctuated::Punctuated::parse_terminated);
            if let Ok(list) = args {
                if let Some(fmt_str) = list.first().and_then(|e| eval_str(e, &HashMap::new())) {
                    if let Some((prefix, _)) = fmt_str.split_once('{') {
                        return Some(prefix.to_owned());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_option_str(expr: &Expr) -> Option<String> {
    if let Expr::Call(c) = expr {
        if last_path_segment(&c.func).as_deref() == Some("Some") {
            return c.args.first().and_then(|a| eval_str(a, &HashMap::new()));
        }
    }
    None
}

fn extract_text_input_target(
    expr: &Expr,
    aliases: &HashMap<String, String>,
) -> Option<(String, Option<String>)> {
    let hint = find_hint_text_in_expr(expr);
    let inner = match expr {
        Expr::MethodCall(mc) => &*mc.receiver,
        other => other,
    };
    if let Expr::Call(c) = inner {
        if last_path_segment(&c.func).as_deref() == Some("text_input") {
            if let Some(rp) = c
                .args
                .first()
                .and_then(|a| extract_config_field_path(a, aliases))
            {
                return Some((rp, hint));
            }
        }
    }
    None
}

fn find_hint_text_in_expr(expr: &Expr) -> Option<String> {
    match expr {
        Expr::MethodCall(mc) => {
            if mc.method == "hint_text" {
                return mc.args.first().and_then(|a| eval_str(a, &HashMap::new()));
            }
            find_hint_text_in_expr(&mc.receiver)
                .or_else(|| mc.args.iter().find_map(find_hint_text_in_expr))
        }
        Expr::Call(c) => c.args.iter().find_map(find_hint_text_in_expr),
        _ => None,
    }
}

fn find_first_config_assign_target(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Block(b) => find_first_config_assign_target_in_stmts(&b.block.stmts, &HashMap::new()),
        Expr::Assign(a) => extract_config_field_path(&a.left, &HashMap::new()),
        Expr::If(ei) => {
            find_first_config_assign_target_in_stmts(&ei.then_branch.stmts, &HashMap::new())
        }
        _ => None,
    }
}

fn find_first_config_assign_target_in_stmts(
    stmts: &[Stmt],
    aliases: &HashMap<String, String>,
) -> Option<String> {
    for stmt in stmts {
        if let Stmt::Expr(e, _) = stmt {
            match e {
                Expr::Assign(a) => {
                    if let Some(p) = extract_config_field_path(&a.left, aliases) {
                        return Some(p);
                    }
                }
                Expr::If(ei) => {
                    if let Some(p) =
                        find_first_config_assign_target_in_stmts(&ei.then_branch.stmts, aliases)
                    {
                        return Some(p);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn find_first_mut_config_ref_in_stmts(
    stmts: &[Stmt],
    aliases: &HashMap<String, String>,
) -> Option<String> {
    for stmt in stmts {
        if let Stmt::Expr(e, _) = stmt {
            if let Some(p) = find_first_mut_config_ref(e, aliases) {
                return Some(p);
            }
        }
    }
    None
}

fn find_first_mut_config_ref(expr: &Expr, aliases: &HashMap<String, String>) -> Option<String> {
    if let Some(p) = extract_config_field_path(expr, aliases) {
        return Some(p);
    }
    match expr {
        Expr::Binary(b) => find_first_mut_config_ref(&b.left, aliases)
            .or_else(|| find_first_mut_config_ref(&b.right, aliases)),
        Expr::MethodCall(mc) => find_first_mut_config_ref(&mc.receiver, aliases).or_else(|| {
            mc.args
                .iter()
                .find_map(|a| find_first_mut_config_ref(a, aliases))
        }),
        Expr::Call(c) => c
            .args
            .iter()
            .find_map(|a| find_first_mut_config_ref(a, aliases)),
        _ => None,
    }
}

fn find_then_some_int_in_stmts(stmts: &[Stmt]) -> Option<JsonVal> {
    let text = stmts_to_compact_text(stmts);
    let idx = text.find("then_some")?;
    let rest = &text[idx + "then_some".len()..];
    let open = rest.find('(')?;
    let inner = &rest[open + 1..];
    let close = inner.find(')')?;
    inner[..close].trim().parse::<i64>().ok().map(JsonVal::Int)
}

fn find_range_in_stmts(stmts: &[Stmt]) -> Option<(i64, i64)> {
    for stmt in stmts {
        if let Stmt::Expr(e, _) = stmt {
            if let Some(r) = find_inclusive_range_in_expr(e) {
                return Some(r);
            }
        }
    }
    None
}

fn find_inclusive_range_in_expr(expr: &Expr) -> Option<(i64, i64)> {
    match expr {
        Expr::Range(r) => {
            let lo = r.start.as_deref().and_then(eval_int)?;
            let hi = r.end.as_deref().and_then(eval_int)?;
            Some((lo, hi))
        }
        Expr::Paren(p) => find_inclusive_range_in_expr(&p.expr),
        Expr::Unary(u) => find_inclusive_range_in_expr(&u.expr),
        Expr::Binary(b) => {
            find_inclusive_range_in_expr(&b.left).or_else(|| find_inclusive_range_in_expr(&b.right))
        }
        Expr::MethodCall(mc) => find_inclusive_range_in_expr(&mc.receiver)
            .or_else(|| mc.args.iter().find_map(find_inclusive_range_in_expr)),
        Expr::Call(c) => c.args.iter().find_map(find_inclusive_range_in_expr),
        _ => None,
    }
}

fn extract_selectable_value(
    expr: &Expr,
    aliases: &HashMap<String, String>,
) -> Option<(String, String, String)> {
    let mc = match expr {
        Expr::MethodCall(outer) if outer.method == "changed" => match &*outer.receiver {
            Expr::MethodCall(inner) => inner,
            _ => return None,
        },
        Expr::MethodCall(inner) => inner,
        _ => return None,
    };
    if mc.method != "selectable_value" {
        return None;
    }
    let rp = extract_config_field_path(mc.args.first()?, aliases)?;
    let variant = last_path_segment(mc.args.get(1)?)?;
    let label = eval_str(mc.args.get(2)?, &HashMap::new())?;
    Some((rp, variant, label))
}

fn ident_of_expr(expr: &Expr) -> Option<String> {
    if let Expr::Path(ExprPath { path, .. }) = expr {
        if path.segments.len() == 1 {
            return Some(path.segments[0].ident.to_string());
        }
    }
    None
}

fn last_path_segment(expr: &Expr) -> Option<String> {
    if let Expr::Path(ep) = expr {
        return path_last(&ep.path);
    }
    None
}

fn pat_last_ident(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Path(pp) => path_last(&pp.path),
        Pat::Ident(pi) => Some(pi.ident.to_string()),
        _ => None,
    }
}

fn path_last(path: &syn::Path) -> Option<String> {
    path.segments.last().map(|s| s.ident.to_string())
}

fn expr_ends_with_path(expr: &Expr, ty: &str, method: &str) -> bool {
    if let Expr::Path(ep) = expr {
        let segs: Vec<String> = ep
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        return segs.len() >= 2 && segs[segs.len() - 2] == ty && segs[segs.len() - 1] == method;
    }
    false
}

fn path_joined(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn type_to_string(ty: &Type) -> String {
    match ty {
        Type::Path(tp) => {
            let mut s = String::new();
            for (idx, seg) in tp.path.segments.iter().enumerate() {
                if idx > 0 {
                    s.push_str("::");
                }
                s.push_str(&seg.ident.to_string());
                if let syn::PathArguments::AngleBracketed(ab) = &seg.arguments {
                    s.push('<');
                    let args: Vec<String> = ab
                        .args
                        .iter()
                        .filter_map(|a| match a {
                            syn::GenericArgument::Type(t) => Some(type_to_string(t)),
                            _ => None,
                        })
                        .collect();
                    s.push_str(&args.join(", "));
                    s.push('>');
                }
            }
            s
        }
        Type::Array(arr) => format!("[{}; _]", type_to_string(&arr.elem)),
        _ => String::new(),
    }
}

fn to_snake_case(input: &str) -> String {
    let mut out = String::new();
    for (i, ch) in input.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn expr_to_compact_text(expr: &Expr) -> String {
    expr.to_token_stream().to_string()
}

fn stmts_to_compact_text(stmts: &[Stmt]) -> String {
    let mut out = String::new();
    for stmt in stmts {
        let _ = write!(out, "{} ", stmt.to_token_stream());
    }
    out
}
