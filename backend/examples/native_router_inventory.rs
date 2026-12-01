//! 静态抽取 Rust 源码中的 Axum 路由候选，不宣称它们均被运行时挂载。
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use syn::{
    visit::{self, Visit},
    Attribute, Expr, ExprCall, ExprMethodCall, ItemFn, ItemMod, Lit, Meta,
};

#[derive(Default)]
struct Routes {
    candidates: Vec<(String, Vec<String>)>,
    unresolved: Vec<String>,
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().segments.last().is_some_and(|segment| segment.ident == "test")
            || (attr.path().is_ident("cfg")
                && matches!(attr.parse_args::<Meta>(), Ok(Meta::Path(path)) if path.is_ident("test")))
    })
}

struct Methods(BTreeSet<String>);
impl<'ast> Visit<'ast> for Methods {
    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if let Expr::Path(path) = node.func.as_ref() {
            if let Some(method) = path.path.segments.last() {
                self.add(&method.ident.to_string());
            }
        }
        visit::visit_expr_call(self, node);
    }
    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.add(&node.method.to_string());
        visit::visit_expr_method_call(self, node);
    }
}
impl Methods {
    fn add(&mut self, raw: &str) {
        if matches!(
            raw,
            "get" | "post" | "put" | "patch" | "delete" | "head" | "options" | "any"
        ) {
            self.0.insert(raw.to_ascii_uppercase());
        }
    }
}
impl<'ast> Visit<'ast> for Routes {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !test_only(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if !test_only(&node.attrs) {
            visit::visit_item_fn(self, node);
        }
    }
    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        match node.method.to_string().as_str() {
            "route" | "route_service" => {
                let path = node.args.first().and_then(|expr| match expr {
                    Expr::Lit(lit) => match &lit.lit {
                        Lit::Str(value) => Some(value.value()),
                        _ => None,
                    },
                    _ => None,
                });
                let mut methods = Methods(BTreeSet::new());
                if let Some(handler) = node.args.iter().nth(1) {
                    methods.visit_expr(handler);
                }
                match path {
                    Some(path) if !methods.0.is_empty() && !methods.0.contains("ANY") => self
                        .candidates
                        .push((path, methods.0.into_iter().collect())),
                    Some(path) => self.unresolved.push(format!("method:{path}")),
                    None => self.unresolved.push("dynamic-route".into()),
                }
            }
            "nest" | "nest_service" => self.unresolved.push(format!("{}-prefix", node.method)),
            _ => {}
        }
        visit::visit_expr_method_call(self, node);
    }
}

fn source_files(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            source_files(&entry.path(), files)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "rs") {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_files(&root, &mut files)?;
    files.sort();
    let mut candidates = Vec::new();
    let mut unresolved = Vec::new();
    let mut file_digests = std::collections::BTreeMap::new();
    for file in files {
        let relative = file
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(&file)?;
        file_digests.insert(
            relative.clone(),
            hex::encode(Sha256::digest(source.as_bytes())),
        );
        let parsed = syn::parse_file(&source)
            .map_err(|error| anyhow::anyhow!("无法解析 {relative}: {error}"))?;
        let mut routes = Routes::default();
        routes.visit_file(&parsed);
        candidates.extend(
            routes
                .candidates
                .into_iter()
                .map(|(path, methods)| json!({"file":relative,"path":path,"methods":methods})),
        );
        unresolved.extend(
            routes
                .unresolved
                .into_iter()
                .map(|reason| json!({"file":relative,"reason":reason})),
        );
    }
    println!(
        "{}",
        serde_json::to_string(
            &json!({"schemaVersion":1,"sourceRoot":"backend/src","candidates":candidates,"unresolved":unresolved,"fileDigests":file_digests})
        )?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_chained_methods_and_keeps_unresolved_explicit() {
        let syntax = syn::parse_file(r#"
          fn routes() { Router::new().route("/api/items", get(list).post(create))
              .route(PATH, get(item)).route("/api/unknown", handler).nest("/api/nested", other()); }
          #[cfg(test)] mod tests { fn fixture() { Router::new().route("/api/fixture", get(fake)); } }
          #[tokio::test] async fn fixture() { Router::new().route("/api/test", get(fake)); }
        "#).unwrap();
        let mut routes = Routes::default();
        routes.visit_file(&syntax);
        assert_eq!(
            routes.candidates,
            vec![("/api/items".into(), vec!["GET".into(), "POST".into()])]
        );
        assert_eq!(routes.unresolved.len(), 3);
    }
}
