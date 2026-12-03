//! 插件私有数据：键值存储与配置值。位于 `<工作区>/.mochi/plugin-data/<id>/`，
//! 与插件包目录分开，重新安装或更新插件不会丢失数据。
use anyhow::{bail, Result};
use mochi_core::plugins::Manifest;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// 单个插件存储文件的上限。
pub const STORAGE_LIMIT: usize = 4 * 1024 * 1024;

pub fn data_dir(workspace: &Path, plugin: &str) -> PathBuf {
    workspace.join(".mochi").join("plugin-data").join(plugin)
}

fn read_object(path: &Path) -> Result<Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes)? {
            Value::Object(map) => Ok(map),
            _ => bail!(
                "{}",
                if crate::is_en() {
                    format!("{} is not a JSON object", path.display())
                } else {
                    format!("{} 不是 JSON 对象", path.display())
                }
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.into()),
    }
}

fn write_object(path: &Path, map: &Map<String, Value>) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(map)?;
    if bytes.len() > STORAGE_LIMIT {
        bail!(
            "{}",
            if crate::is_en() {
                format!(
                    "Plugin storage exceeded {} MiB limit",
                    STORAGE_LIMIT / 1024 / 1024
                )
            } else {
                format!("插件存储超过 {} MiB 上限", STORAGE_LIMIT / 1024 / 1024)
            }
        );
    }
    mochi_core::fs_atomic::write_atomic(path, &bytes)?;
    Ok(())
}

pub struct Storage {
    file: PathBuf,
}

impl Storage {
    pub fn new(workspace: &Path, plugin: &str) -> Self {
        Self {
            file: data_dir(workspace, plugin).join("storage.json"),
        }
    }
    pub fn get(&self, key: &str) -> Result<Value> {
        Ok(read_object(&self.file)?.remove(key).unwrap_or(Value::Null))
    }
    pub fn set(&self, key: &str, value: Value) -> Result<()> {
        if key.is_empty() || key.len() > 256 {
            bail!(
                "{}",
                crate::tr(
                    "存储键长度应为 1–256",
                    "Storage key length must be between 1 and 256"
                )
            );
        }
        let mut map = read_object(&self.file)?;
        if value.is_null() {
            map.remove(key);
        } else {
            map.insert(key.to_owned(), value);
        }
        write_object(&self.file, &map)
    }
    pub fn keys(&self) -> Result<Vec<String>> {
        Ok(read_object(&self.file)?.keys().cloned().collect())
    }
}

/// 插件配置：清单 `contributes.configuration` 声明默认值，用户值覆盖默认值。
pub struct Config<'a> {
    file: PathBuf,
    manifest: &'a Manifest,
}

impl<'a> Config<'a> {
    pub fn new(workspace: &Path, manifest: &'a Manifest) -> Self {
        Self {
            file: data_dir(workspace, &manifest.id).join("config.json"),
            manifest,
        }
    }

    /// 所有配置项的当前值（用户值优先，其次默认值）。
    pub fn all(&self) -> Result<Map<String, Value>> {
        let user = read_object(&self.file)?;
        let mut out = Map::new();
        for item in &self.manifest.contributes().configuration {
            let value = user
                .get(&item.key)
                .cloned()
                .unwrap_or_else(|| item.default.clone());
            out.insert(item.key.clone(), value);
        }
        Ok(out)
    }

    pub fn get(&self, key: &str) -> Result<Value> {
        Ok(self.all()?.remove(key).unwrap_or(Value::Null))
    }

    /// 写入一个已声明的配置项，按声明类型校验。`null` 恢复默认值。
    pub fn set(&self, key: &str, value: Value) -> Result<()> {
        let Some(item) = self
            .manifest
            .contributes()
            .configuration
            .iter()
            .find(|c| c.key == key)
        else {
            bail!(
                "{}",
                if crate::is_en() {
                    format!("Plugin did not declare setting {key}")
                } else {
                    format!("插件没有声明配置项 {key}")
                }
            );
        };
        let valid = match item.kind.as_str() {
            _ if value.is_null() => true,
            "boolean" => value.is_boolean(),
            "number" => value.is_number(),
            "string" => value.is_string(),
            "enum" => item.options.contains(&value),
            _ => false,
        };
        if !valid {
            bail!(
                "{}",
                if crate::is_en() {
                    format!("Setting {key} expects value type {}", item.kind)
                } else {
                    format!("配置 {key} 的值类型应为 {}", item.kind)
                }
            );
        }
        let mut user = read_object(&self.file)?;
        if value.is_null() {
            user.remove(key);
        } else {
            user.insert(key.to_owned(), value);
        }
        write_object(&self.file, &user)
    }
}
