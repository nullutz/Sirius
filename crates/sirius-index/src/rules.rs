use crate::Entry;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Apps,
    Documents,
    Images,
    Media,
    Archives,
    Development,
    Folders,
    Inbox,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Apps,
        Self::Documents,
        Self::Images,
        Self::Media,
        Self::Archives,
        Self::Development,
        Self::Folders,
        Self::Inbox,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Apps => "应用程序",
            Self::Documents => "文档",
            Self::Images => "图片",
            Self::Media => "音视频",
            Self::Archives => "压缩包",
            Self::Development => "开发文件",
            Self::Folders => "文件夹",
            Self::Inbox => "收件箱",
        }
    }
}

fn extension(item: &Entry) -> String {
    item.path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

pub fn builtin(item: &Entry) -> Category {
    if item.is_dir {
        return Category::Folders;
    }
    match extension(item).as_str() {
        "exe" | "lnk" | "url" | "appref-ms" | "msi" | "msix" | "appx" | "msc" | "com"
        | "website" => Category::Apps,
        "txt" | "pdf" | "doc" | "docx" | "docm" | "wps" | "xls" | "xlsx" | "xlsm" | "ppt"
        | "pptx" | "rtf" | "odt" | "ods" | "odp" | "csv" | "tsv" | "md" | "epub" | "html"
        | "htm" | "xps" | "one" | "eml" | "mobi" => Category::Documents,
        "png" | "jpg" | "jpeg" | "webp" | "heic" | "heif" | "avif" | "svg" | "tif" | "tiff"
        | "gif" | "bmp" | "ico" | "jfif" | "dng" | "cr2" | "raw" | "psd" => Category::Images,
        "mp4" | "m4v" | "mov" | "wmv" | "webm" | "avi" | "mkv" | "flv" | "mpg" | "mpeg" | "tsm"
        | "m2ts" | "mp3" | "wav" | "wma" | "aac" | "flac" | "ogg" | "m4a" | "opus" | "mid"
        | "aiff" => Category::Media,
        "rar" | "zip" | "7z" | "gz" | "tgz" | "tar" | "xz" | "bz2" | "zst" | "cab" | "iso"
        | "lz4" | "lzma" => Category::Archives,
        "c" | "cpp" | "h" | "hpp" | "cc" | "rs" | "cs" | "go" | "py" | "pyw" | "ipynb" | "sh"
        | "ps1" | "cmd" | "bat" | "lua" | "java" | "kt" | "class" | "jar" | "js" | "ts" | "tsx"
        | "jsx" | "vue" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql"
        | "sln" | "csproj" | "vcxproj" | "php" | "r" | "rb" | "swift" | "dart" | "m" | "tex" => {
            Category::Development
        }
        _ => Category::Inbox,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleKind {
    Extension,
    Prefix,
    Regex,
    Directory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub kind: RuleKind,
    pub pattern: String,
    pub panel: u64,
}

enum Matcher {
    Extension(Vec<String>),
    Prefix(String),
    Regex(Regex),
    Directory(String),
}

/// Order is significant. Apply only after checking the user's explicit pins.
/// Compiled once per ruleset, not once per item.
#[derive(Default)]
pub struct Rules(Vec<(Matcher, u64)>);

fn normalized_dir(dir: &str) -> String {
    dir.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

impl Rules {
    pub fn compile(rules: &[Rule]) -> Result<Self, String> {
        let mut result = Vec::with_capacity(rules.len());
        for (i, rule) in rules.iter().enumerate() {
            let p = rule.pattern.trim();
            if p.is_empty() || p.len() > 4096 {
                return Err(sirius_i18n::tf!("第 {} 条规则为空或过长", i + 1));
            }
            let matcher = match rule.kind {
                RuleKind::Extension => {
                    let exts: Vec<_> = p
                        .split([',', ';', '，', '；', ' '])
                        .map(|s| {
                            s.trim()
                                .trim_start_matches("*.")
                                .trim_start_matches('.')
                                .to_lowercase()
                        })
                        .filter(|s| !s.is_empty())
                        .collect();
                    if exts.is_empty() {
                        return Err(sirius_i18n::tf!("第 {} 条规则缺少扩展名", i + 1));
                    }
                    Matcher::Extension(exts)
                }
                RuleKind::Prefix => Matcher::Prefix(p.to_lowercase()),
                RuleKind::Regex => Matcher::Regex(
                    RegexBuilder::new(p)
                        .size_limit(2 << 20)
                        .build()
                        .map_err(|e| sirius_i18n::tf!("第 {} 条正则表达式无效\n{e}", i + 1))?,
                ),
                RuleKind::Directory => Matcher::Directory(normalized_dir(p)),
            };
            result.push((matcher, rule.panel));
        }
        Ok(Self(result))
    }

    pub fn classify(&self, item: &Entry) -> Option<u64> {
        if self.0.is_empty() {
            return None;
        }
        let name = item.name.to_lowercase();
        self.0.iter().find_map(|(matcher, panel)| {
            let matches = match matcher {
                Matcher::Extension(exts) => {
                    !item.is_dir
                        && exts.iter().any(|ext| {
                            name.strip_suffix(ext)
                                .is_some_and(|prefix| prefix.ends_with('.') && prefix.len() > 1)
                        })
                }
                Matcher::Prefix(p) => name.starts_with(p),
                Matcher::Regex(re) => re.is_match(&item.name),
                Matcher::Directory(dir) => item
                    .path
                    .parent()
                    .is_some_and(|p| normalized_dir(&p.to_string_lossy()) == *dir),
            };
            matches.then_some(*panel)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Entry {
        Entry {
            path: r"C:\Data\发票-123.PDF".into(),
            name: "发票-123.PDF".into(),
            size: 1,
            modified: 0,
            id: None,
            is_dir: false,
            type_icon_only: false,
            path_bound: false,
        }
    }

    #[test]
    fn case_folding_order_and_folder_priority() {
        let mut item = sample();
        let rules = [
            Rule {
                kind: RuleKind::Regex,
                pattern: r"^发票-\d+".into(),
                panel: 1,
            },
            Rule {
                kind: RuleKind::Prefix,
                pattern: "发票".into(),
                panel: 2,
            },
            Rule {
                kind: RuleKind::Extension,
                pattern: "*.doc; .pdf".into(),
                panel: 3,
            },
            Rule {
                kind: RuleKind::Directory,
                pattern: "c:/DATA/".into(),
                panel: 4,
            },
        ];
        for i in 0..rules.len() {
            assert_eq!(
                Rules::compile(&rules[i..]).unwrap().classify(&item),
                Some(i as u64 + 1)
            );
        }
        assert_eq!(builtin(&item), Category::Documents);
        item.is_dir = true;
        assert_eq!(builtin(&item), Category::Folders);
        assert_eq!(
            Rules::compile(&rules[2..]).unwrap().classify(&item),
            Some(4)
        );
        assert!(Rules::compile(&[]).unwrap().classify(&item).is_none());
    }

    #[test]
    fn invalid_rules_fail_at_configuration_time() {
        for pattern in ["", "(", "[", "(?<=a)b"] {
            assert!(
                Rules::compile(&[Rule {
                    kind: RuleKind::Regex,
                    pattern: pattern.into(),
                    panel: 1
                }])
                .is_err()
            );
        }
    }
}
