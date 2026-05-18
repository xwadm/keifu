//! 配置管理

use std::fs;

use serde::Deserialize;

/// 应用程序配置
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub refresh: RefreshConfig,
    pub scroll: ScrollConfig,
}

/// 自动刷新配置
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RefreshConfig {
    /// 启用本地状态的自动刷新（提交、分支、工作树）
    pub auto_refresh: bool,
    /// 本地刷新间隔，单位秒（最小值：1，默认值：10）
    #[serde(deserialize_with = "deserialize_refresh_interval")]
    pub refresh_interval: u64,
    /// 启用从远程自动获取
    pub auto_fetch: bool,
    /// 远程获取间隔，单位秒（最小值：10，默认值：60）
    #[serde(deserialize_with = "deserialize_fetch_interval")]
    pub fetch_interval: u64,
}

impl Default for RefreshConfig {
    fn default() -> Self {
        Self {
            auto_refresh: true,
            refresh_interval: 10,
            auto_fetch: true,
            fetch_interval: 60,
        }
    }
}

/// 滚动归一化配置
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ScrollConfig {
    /// 一个滚轮刻度对应的滚动事件数量（最小值：1）
    #[serde(deserialize_with = "deserialize_events_per_notch")]
    pub events_per_notch: Option<i32>,
}

fn deserialize_refresh_interval<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = u64::deserialize(deserializer)?;
    Ok(value.max(1))
}

fn deserialize_fetch_interval<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = u64::deserialize(deserializer)?;
    Ok(value.max(10))
}

fn deserialize_events_per_notch<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<i32>::deserialize(deserializer)?;
    Ok(value.map(|v| v.max(1)))
}

impl Config {
    /// 从 ~/.config/keifu/config.toml 加载配置
    /// 若文件不存在或无效则返回默认配置
    pub fn load() -> Self {
        let path = dirs::config_dir()
            .map(|p| p.join("keifu/config.toml"))
            .filter(|p| p.exists());

        let Some(path) = path else {
            return Self::default();
        };

        fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str(&content).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn scroll_events_per_notch_defaults_to_none() {
        let cfg = Config::default();
        assert_eq!(cfg.scroll.events_per_notch, None);
    }

    #[test]
    fn scroll_events_per_notch_is_clamped_to_one() {
        let cfg: Config = toml::from_str("[scroll]\nevents_per_notch = 0").unwrap();
        assert_eq!(cfg.scroll.events_per_notch, Some(1));
    }
}