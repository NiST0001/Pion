//! Local previews from the same Markdown tree as the displayed reply.
use gpui::{Div, ObjectFit, StyledImage, div, img, prelude::*, px, retain_all};
use gpui_base::text::markdown_ast::Node;
use pion_native_dev::image_attachment::image_attachment_mime;
use std::{collections::HashMap, path::{Path, PathBuf}};
use url::Url;

#[derive(Default)]
pub(super) struct Images(Vec<String>);

impl Images {
    pub(super) fn collect(&mut self, node: &Node, definitions: &HashMap<&str, &str>) {
        match node {
            Node::Image(image) => self.push(&image.url),
            Node::Link(link) => {
                self.push(&link.url);
                for child in &link.children {
                    if matches!(child, Node::Image(_) | Node::ImageReference(_)) {
                        self.collect(child, definitions);
                    }
                }
            }
            Node::ImageReference(image) => {
                if let Some(url) = definitions.get(image.identifier.as_str()) { self.push(url); }
            }
            Node::LinkReference(link) => {
                if let Some(url) = definitions.get(link.identifier.as_str()) { self.push(url); }
            }
            Node::InlineCode(code) => self.push(&code.value),
            Node::Text(text) => {
                for word in text.value.split(|c: char| c.is_whitespace() || "，。；：、！？（）【】‘’“”".contains(c)) {
                    self.push(word.trim_matches(&['(', ')', '[', ']', '<', '>', '"', '\'', ',', ';'][..]).trim_end_matches('.'));
                }
            }
            _ => {
                if let Some(children) = node.children() {
                    for child in children { self.collect(child, definitions); }
                }
            }
        }
    }

    fn push(&mut self, value: &str) {
        let path = value.split(['?', '#']).next().unwrap_or_default();
        if matches!(image_attachment_mime(path), Some(mime) if !matches!(mime, "image/avif" | "image/heic")) {
            self.0.push(value.to_owned());
        }
    }

    pub(super) fn append(&self, body: Div, cwd: &str, measure: bool) -> Div {
        body.children(self.paths(cwd).into_iter().enumerate().map(|(slot, path)| {
            // Keep the same extent during anchor measurement, loading and playback.
            let frame = div().w(px(480.)).max_w_full().h(px(300.)).flex_none().overflow_hidden();
            if measure { return frame.into_any_element(); }
            let label = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            frame.image_cache(retain_all(format!("reply-image-{}", path.display())))
                .child(img(path).id(("reply-picture", slot)).size_full().object_fit(ObjectFit::Contain)
                    .with_fallback(move || div().child(format!("无法预览：{label}")).into_any_element()))
                .into_any_element()
        }))
    }

    fn paths(&self, cwd: &str) -> Vec<PathBuf> {
        if self.0.is_empty() { return Vec::new(); }
        let base = Url::from_directory_path(cwd).ok();
        let mut paths = Vec::new();
        for value in &self.0 {
            let raw = value.strip_prefix("sandbox:").unwrap_or(value);
            if raw.starts_with("//") || raw.starts_with(r"\\") { continue; }
            let path = if Path::new(raw).is_absolute() && (cfg!(windows) || !raw.contains(['%', '?', '#'])) {
                PathBuf::from(raw)
            } else {
                let url = if Path::new(raw).is_absolute() {
                    Url::parse(&format!("file://{raw}"))
                } else {
                    Url::options().base_url(base.as_ref()).parse(raw)
                };
                let Ok(url) = url else { continue };
                if url.scheme() != "file" || url.host_str().is_some() { continue; }
                let Ok(path) = url.to_file_path() else { continue };
                path
            };
            if !paths.contains(&path) { paths.push(path); }
        }
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_markdown_blocks::OwnedBlocks;

    #[test]
    fn reply_paths_follow_markdown_and_skip_remote_images_and_code_blocks() {
        let mut body = OwnedBlocks::default();
        body.update("![图](art/a%20b.png) [动图][g] `art/a b.png`\n\n结果：art/动画.webp。\n\n[g]: ./art/movie.gif\n\n```\nexample.png\n```\n\n[远程](https://example.org/x.png) ![](//example.org/y.gif)");
        let root = std::env::current_dir().unwrap();
        assert_eq!(body.images.paths(root.to_str().unwrap()), [root.join("art/a b.png"), root.join("art/movie.gif"), root.join("art/动画.webp")]);
        let absolute = root.join("movie.gif");
        body.update(&format!("`{}` [查看]({})", absolute.display(), url::Url::from_file_path(&absolute).unwrap()));
        assert_eq!(body.images.paths(""), [absolute]);
        body.update("完成");
        assert!(body.images.paths(root.to_str().unwrap()).is_empty());
    }
}
