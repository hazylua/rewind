use std::slice;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::core::{BOOL, Error, PCSTR, Result, s};

const SHADER: &str = include_str!("load.hlsl");
const SIDE: u32 = 1024;
const QUEUED: usize = 3;

pub fn run(duration: Duration) -> Result<()> {
    let (mut device, mut context, mut code) = (None, None, None);
    // SAFETY: every pointer refers to live data or a live local.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device: ID3D11Device = device.ok_or_else(Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(Error::empty)?;
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut code,
            None,
        )?;
        let code = code.ok_or_else(Error::empty)?;
        let code =
            slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let mut shader = None;
        device.CreateComputeShader(code, None, Some(&mut shader))?;
        let description = D3D11_TEXTURE2D_DESC {
            Width: SIDE,
            Height: SIDE,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(Error::empty)?;
        let mut view = None;
        device.CreateUnorderedAccessView(&texture, None, Some(&mut view))?;
        let mut done = Vec::new();
        for _ in 0..QUEUED {
            let mut query = None;
            let kind = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
            device.CreateQuery(&kind, Some(&mut query))?;
            done.push(query.ok_or_else(Error::empty)?);
        }
        context.CSSetShader(shader.as_ref(), None);
        context.CSSetUnorderedAccessViews(0, 1, Some(&view), None);

        let start = Instant::now();
        let mut round = 0;
        while start.elapsed() < duration {
            let query = &done[round % QUEUED];
            if round >= QUEUED {
                let mut finished = BOOL(0);
                while !finished.as_bool() {
                    let bytes = size_of::<BOOL>() as u32;
                    context.GetData(query, Some((&raw mut finished).cast()), bytes, 0)?;
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
            context.Dispatch(SIDE / 8, SIDE / 8, 1);
            context.End(query);
            context.Flush();
            round += 1;
        }
        println!("load_rounds={round}");
    }
    Ok(())
}
