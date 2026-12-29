use anyhow::{anyhow, Result};

use super::models::{NormalizedChannelConfig, NvrConfig, NvrProfile, NvrVendor};
use crate::security::{validate_nvr_host, validate_rtsp_url};

/// Common interface that every NVR manufacturer adapter must implement.
/// Keeps vendor-specific RTSP URL templates and channel numbering isolated
/// while producing a unified `NormalizedChannelConfig` for the common RTSP engine.
pub trait NvrAdapter: Send + Sync {
    fn vendor(&self) -> NvrVendor;

    /// Return all known model profiles for this vendor.
    fn profiles(&self) -> Vec<NvrProfile>;

    /// Return the best-matching profile for an optional model name, or the vendor default.
    fn profile_for_model(&self, model: Option<&str>) -> NvrProfile;

    /// Validate NVR configuration (host/IP SSRF check, port, channel count, templates).
    fn validate_nvr_config(&self, config: &NvrConfig) -> Result<()> {
        if config.name.trim().is_empty() {
            return Err(anyhow!("NVR name cannot be empty"));
        }
        validate_nvr_host(&config.ip_address)?;
        if config.rtsp_port <= 0 || config.rtsp_port > 65535 {
            return Err(anyhow!("RTSP port must be between 1 and 65535"));
        }
        if config.channel_count <= 0 || config.channel_count > 256 {
            return Err(anyhow!("Channel count must be between 1 and 256"));
        }
        if config.channel_start_index < 0 || config.channel_start_index > 1000 {
            return Err(anyhow!("Channel start index must be between 0 and 1000"));
        }
        let transport = config.transport_protocol.to_ascii_lowercase();
        if transport != "tcp" && transport != "udp" {
            return Err(anyhow!("Transport protocol must be 'tcp' or 'udp'"));
        }
        Ok(())
    }

    /// Build `(main_stream_url, sub_stream_url)` for a given channel number.
    /// Credentials are NOT embedded in the returned URLs; they are injected at ingestion time.
    fn build_rtsp_urls(
        &self,
        config: &NvrConfig,
        channel_number: i64,
        profile: &NvrProfile,
    ) -> Result<(String, Option<String>)> {
        let main_tpl = config
            .main_url_template
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&profile.main_url_template);

        let sub_tpl = config
            .sub_url_template
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(profile.sub_url_template.as_deref());

        let main_url = render_rtsp_template(
            main_tpl,
            &config.ip_address,
            config.rtsp_port,
            channel_number,
            config.channel_start_index,
        )?;

        let sub_url = match sub_tpl {
            Some(tpl) => Some(render_rtsp_template(
                tpl,
                &config.ip_address,
                config.rtsp_port,
                channel_number,
                config.channel_start_index,
            )?),
            None => None,
        };

        self.validate_stream_config(&main_url, sub_url.as_deref())?;
        Ok((main_url, sub_url))
    }

    /// Map all configured NVR channels into normalized channel configurations.
    fn map_channels(&self, config: &NvrConfig) -> Result<Vec<NormalizedChannelConfig>> {
        self.validate_nvr_config(config)?;
        let profile = self.profile_for_model(config.model.as_deref());
        let mut channels = Vec::with_capacity(config.channel_count as usize);

        for offset in 0..config.channel_count {
            let ch_num = config.channel_start_index + offset;
            let (main_url, sub_url) = self.build_rtsp_urls(config, ch_num, &profile)?;
            channels.push(NormalizedChannelConfig {
                channel_number: ch_num,
                camera_name: format!("{} - CH{:02}", config.name, ch_num),
                main_stream_url: main_url,
                sub_stream_url: sub_url,
                transport_protocol: config.transport_protocol.clone(),
                codec: "H.264".to_string(),
                resolution: "Auto".to_string(),
                fps: 0.0,
                enabled: true,
            });
        }

        Ok(channels)
    }

    /// Validate that generated or manually overridden stream URLs are valid and safe RTSP URLs.
    fn validate_stream_config(&self, main_url: &str, sub_url: Option<&str>) -> Result<()> {
        validate_rtsp_url(main_url)?;
        if let Some(sub) = sub_url {
            if !sub.trim().is_empty() {
                validate_rtsp_url(sub)?;
            }
        }
        Ok(())
    }
}

/// Render an RTSP URL template using safe placeholder substitution.
/// Supported placeholders:
/// - `{host}`: NVR IP or hostname (IPv6 bracketed automatically if needed)
/// - `{port}`: RTSP port
/// - `{channel}`: channel number (e.g. 1..N)
/// - `{channel_pad2}`: zero-padded 2-digit channel number (e.g. 01..16)
/// - `{channel_zero}`: 0-based channel index relative to `start_index`
pub fn render_rtsp_template(
    template: &str,
    host: &str,
    port: i64,
    channel_number: i64,
    start_index: i64,
) -> Result<String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("RTSP URL template cannot be empty"));
    }

    let formatted_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{}]", host)
    } else {
        host.to_string()
    };

    let channel_zero = (channel_number - start_index).max(0);
    let channel_pad2 = format!("{:02}", channel_number);

    let rendered = trimmed
        .replace("{host}", &formatted_host)
        .replace("{port}", &port.to_string())
        .replace("{channel_pad2}", &channel_pad2)
        .replace("{channel_zero}", &channel_zero.to_string())
        .replace("{channel}", &channel_number.to_string());

    Ok(rendered)
}
