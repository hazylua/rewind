use std::time::Duration;

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use crate::overlay::STYLES;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Direct3D11,
    Direct3D12,
}

#[derive(Clone)]
pub struct Options {
    pub title: String,
    pub api: Api,
    pub frame_time: Option<Duration>,
    pub duration: Duration,
    pub size: (u32, u32),
    pub format: DXGI_FORMAT,
    pub samples: u32,
    pub blit: bool,
    pub warp: bool,
    pub composition: bool,
    pub border: u32,
    pub vsync: bool,
    pub hidden: bool,
    pub resize: bool,
    pub load: bool,
    pub second_queue: bool,
    pub retry: bool,
    pub renew: bool,
    pub second_window: bool,
    pub decoy: bool,
    pub deep: bool,
    pub lose_device: bool,
    pub load_file: Option<String>,
    pub own_direct3d12: Option<String>,
    pub overlay: Option<u32>,
    pub overlay_after: Duration,
    pub overlay_until: Option<Duration>,
}

impl Options {
    pub fn from_arguments(mut arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            title: "rewind-test-game".to_owned(),
            api: Api::Direct3D11,
            frame_time: Some(Duration::from_secs(1) / 60),
            duration: Duration::from_secs(10),
            size: (800, 450),
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            samples: 1,
            blit: false,
            warp: false,
            composition: false,
            border: 0,
            vsync: false,
            hidden: false,
            resize: false,
            load: false,
            second_queue: false,
            retry: false,
            renew: false,
            second_window: false,
            decoy: false,
            deep: false,
            lose_device: false,
            load_file: None,
            own_direct3d12: None,
            overlay: None,
            overlay_after: Duration::ZERO,
            overlay_until: None,
        };
        while let Some(name) = arguments.next() {
            let mut value = || arguments.next().ok_or(format!("no value for {name}"));
            match name.as_str() {
                "--title" => options.title = value()?,
                "--api" => {
                    options.api = match value()?.as_str() {
                        "11" => Api::Direct3D11,
                        "12" => Api::Direct3D12,
                        other => return Err(format!("unknown --api {other}")),
                    }
                }
                "--fps" => {
                    let rate = number(&value()?)?;
                    options.frame_time = (rate > 0).then(|| Duration::from_secs(1) / rate);
                }
                "--seconds" => options.duration = Duration::from_secs(number(&value()?)?.into()),
                "--width" => options.size.0 = number(&value()?)?,
                "--height" => options.size.1 = number(&value()?)?,
                "--format" => {
                    options.format = match value()?.as_str() {
                        "bgra" => DXGI_FORMAT_B8G8R8A8_UNORM,
                        "bgra-srgb" => DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
                        "rgba" => DXGI_FORMAT_R8G8B8A8_UNORM,
                        "rgb10" => DXGI_FORMAT_R10G10B10A2_UNORM,
                        "float" => DXGI_FORMAT_R16G16B16A16_FLOAT,
                        other => return Err(format!("unknown --format {other}")),
                    }
                }
                "--samples" => options.samples = number(&value()?)?,
                "--blit" => options.blit = true,
                "--warp" => options.warp = true,
                "--composition" => options.composition = true,
                "--border" => options.border = number(&value()?)?,
                "--vsync" => options.vsync = true,
                "--hidden" => options.hidden = true,
                "--resize" => options.resize = true,
                "--load" => options.load = true,
                "--second-queue" => options.second_queue = true,
                "--retry" => options.retry = true,
                "--renew" => options.renew = true,
                "--second-window" => options.second_window = true,
                "--decoy" => options.decoy = true,
                "--deep" => options.deep = true,
                "--lose-device" => options.lose_device = true,
                "--load-file" => options.load_file = Some(value()?),
                "--own-d3d12" => options.own_direct3d12 = Some(value()?),
                "--overlay" => {
                    let style = value()?;
                    let known = STYLES.iter().position(|known| *known == style);
                    let number = known.ok_or(format!("unknown --overlay {style}"))?;
                    options.overlay = Some(number as u32);
                }
                "--overlay-after" => {
                    options.overlay_after = Duration::from_secs(number(&value()?)?.into());
                }
                "--overlay-until" => {
                    options.overlay_until = Some(Duration::from_secs(number(&value()?)?.into()));
                }
                other => return Err(format!("unknown option {other}")),
            }
        }
        Ok(options)
    }
}

fn number(text: &str) -> Result<u32, String> {
    text.parse().map_err(|error| format!("{text}: {error}"))
}
