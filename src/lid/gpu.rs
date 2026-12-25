//! Everything Direct3D: one picture in, one full-screen pass out.

use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

pub struct Gpu {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    copied: ID3D11PixelShader,
    opening: ID3D11PixelShader,
    picture: Step,
    sampler: ID3D11SamplerState,
    frame: ID3D11Buffer,
    pictured: bool,
    w: u32,
    h: u32,
}

/// A full-size texture with every mip level, to draw into and then read from.
struct Step {
    view: ID3D11ShaderResourceView,
    target: ID3D11RenderTargetView,
}

/// Direct3D devices and views may be used from any thread; only the context may not.
pub struct Loader {
    device: ID3D11Device,
    w: u32,
    h: u32,
}
pub struct Picture(ID3D11ShaderResourceView);
unsafe impl Send for Loader {}
unsafe impl Send for Picture {}

impl Loader {
    /// Top-down BGRX pixels of the full screen. The upload happens here, not between two frames.
    pub fn load(&self, px: &[u8]) -> Result<Picture> {
        assert_eq!(px.len(), (self.w * self.h * 4) as usize);
        let d = D3D11_TEXTURE2D_DESC {
            Width: self.w,
            Height: self.h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data =
            D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as *const _, SysMemPitch: self.w * 4, SysMemSlicePitch: 0 };
        let (mut t, mut view) = (None, None);
        unsafe {
            self.device.CreateTexture2D(&d, Some(&data), Some(&mut t))?;
            self.device.CreateShaderResourceView(t.as_ref().unwrap(), None, Some(&mut view))?;
        }
        Ok(Picture(view.unwrap()))
    }
}

pub struct Screen {
    chain: IDXGISwapChain1,
    target: ID3D11RenderTargetView,
}

unsafe fn compile(entry: PCSTR, model: PCSTR) -> Result<Vec<u8>> {
    let src = include_str!("effect.hlsl");
    let (mut code, mut errors) = (None, None);
    let r = D3DCompile(
        src.as_ptr() as *const _,
        src.len(),
        None,
        None,
        None,
        entry,
        model,
        D3DCOMPILE_OPTIMIZATION_LEVEL3,
        0,
        &mut code,
        Some(&mut errors),
    );
    let bytes =
        |b: &ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec();
    if let (Err(_), Some(e)) = (&r, &errors) {
        eprintln!("{}", String::from_utf8_lossy(&bytes(e)));
    }
    r?;
    code.as_ref().map(bytes).ok_or_else(|| E_FAIL.into())
}

#[cfg(test)]
/// GetData also succeeds, with S_FALSE, while the answer is still pending.
unsafe fn ready(ctx: &ID3D11DeviceContext, q: &ID3D11Query) -> bool {
    (Interface::vtable(ctx).GetData)(Interface::as_raw(ctx), Interface::as_raw(q), std::ptr::null_mut(), 0, 0) == S_OK
}

#[allow(clippy::too_many_arguments)]
fn texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    mips: u32,
    usage: D3D11_USAGE,
    bind: u32,
    cpu: u32,
    misc: u32,
) -> Result<ID3D11Texture2D> {
    let mut t = None;
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: mips,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: misc,
    };
    unsafe { device.CreateTexture2D(&d, None, Some(&mut t))? };
    Ok(t.unwrap())
}

fn step(device: &ID3D11Device, w: u32, h: u32) -> Result<Step> {
    let bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
    let t = texture(device, w, h, 0, D3D11_USAGE_DEFAULT, bind, 0, D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32)?;
    let (mut view, mut target) = (None, None);
    unsafe {
        device.CreateShaderResourceView(&t, None, Some(&mut view))?;
        device.CreateRenderTargetView(&t, None, Some(&mut target))?;
    }
    Ok(Step { view: view.unwrap(), target: target.unwrap() })
}

impl Gpu {
    pub fn new(w: u32, h: u32) -> Result<Self> {
        unsafe {
            let (mut device, mut ctx) = (None, None);
            // Adapter 0 is the one driving the desktop, so the other GPU can stay asleep.
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            let (mut vs, mut sampler, mut frame) = (None, None, None);
            device.CreateVertexShader(&compile(s!("vs"), s!("vs_5_0"))?, None, Some(&mut vs))?;
            let pixel = |entry| -> Result<ID3D11PixelShader> {
                let mut p = None;
                device.CreatePixelShader(&compile(entry, s!("ps_5_0"))?, None, Some(&mut p))?;
                Ok(p.unwrap())
            };
            let (copied, opening) = (pixel(s!("copied"))?, pixel(s!("opening"))?);
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressV: D3D11_TEXTURE_ADDRESS_MIRROR,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 16,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut frame),
            )?;
            let picture = step(&device, w, h)?;
            Ok(Gpu {
                device,
                ctx,
                vs: vs.unwrap(),
                copied,
                opening,
                picture,
                sampler: sampler.unwrap(),
                frame: frame.unwrap(),
                pictured: false,
                w,
                h,
            })
        }
    }

    /// For making pictures away from the drawing thread.
    pub fn loader(&self) -> Loader {
        Loader { device: self.device.clone(), w: self.w, h: self.h }
    }

    pub fn set_image(&mut self, p: Picture) {
        self.pass(&self.copied, &p.0, &self.picture.target, [0.0; 4]);
        unsafe { self.ctx.GenerateMips(&self.picture.view) };
        self.pictured = true;
    }

    fn pass(
        &self,
        shader: &ID3D11PixelShader,
        from: &ID3D11ShaderResourceView,
        to: &ID3D11RenderTargetView,
        data: [f32; 4],
    ) {
        unsafe {
            let c = &self.ctx;
            c.UpdateSubresource(&self.frame, 0, None, data.as_ptr() as *const _, 0, 0);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: self.w as f32,
                Height: self.h as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(shader, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.frame.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(0, Some(&[None])); // the target may still be bound as an input
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            c.PSSetShaderResources(0, Some(&[Some(from.clone())]));
            c.Draw(3, 0);
        }
    }

    /// `open` is as in effect.hlsl. Black until there is a picture.
    fn draw(&self, target: &ID3D11RenderTargetView, open: f32) {
        if !self.pictured {
            return unsafe { self.ctx.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]) };
        }
        let levels = (self.w.max(self.h) as f32).log2().floor();
        self.pass(&self.opening, &self.picture.view, target, [open, self.w as f32 / self.h as f32, levels, 0.0]);
    }

    pub fn screen(&self, hwnd: HWND) -> Result<Screen> {
        unsafe {
            let factory: IDXGIFactory2 = self.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let chain = factory.CreateSwapChainForHwnd(
                &self.device,
                hwnd,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: self.w,
                    Height: self.h,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    ..Default::default()
                },
                None,
                None,
            )?;
            let _ = self.device.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(1);
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let mut target = None;
            self.device.CreateRenderTargetView(&chain.GetBuffer::<ID3D11Texture2D>(0)?, None, Some(&mut target))?;
            Ok(Screen { chain, target: target.unwrap() })
        }
    }

    /// Draw one frame and wait for the display to take it.
    pub fn show(&self, s: &Screen, open: f32) -> Result<()> {
        self.draw(&s.target, open);
        unsafe { s.chain.Present(1, DXGI_PRESENT(0)).ok() }
    }

    #[cfg(test)]
    /// GPU milliseconds for one frame at each moment given. The GPU is kept busy first, since it
    /// clocks down when idle.
    pub fn cost(&self, moments: &[f32]) -> Result<Vec<f64>> {
        unsafe {
            let t =
                texture(&self.device, self.w, self.h, 1, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, 0)?;
            let mut target = None;
            self.device.CreateRenderTargetView(&t, None, Some(&mut target))?;
            let target = target.unwrap();
            let query = |kind| -> Result<ID3D11Query> {
                let mut q = None;
                self.device.CreateQuery(&D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 }, Some(&mut q))?;
                Ok(q.unwrap())
            };
            let read = |q: &ID3D11Query, to: *mut core::ffi::c_void, n: u32| {
                while !ready(&self.ctx, q) {}
                let _ = self.ctx.GetData(q, Some(to), n, 0);
            };
            let mut out = vec![];
            for f in moments {
                let (span, a, b) = (
                    query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                    query(D3D11_QUERY_TIMESTAMP)?,
                    query(D3D11_QUERY_TIMESTAMP)?,
                );
                self.ctx.Begin(&span);
                self.ctx.End(&a);
                for _ in 0..20 {
                    self.draw(&target, *f);
                }
                self.ctx.End(&b);
                self.ctx.End(&span);
                self.ctx.Flush();
                let (mut d, mut ta, mut tb) = (D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default(), 0u64, 0u64);
                read(&span, &mut d as *mut _ as *mut _, size_of_val(&d) as u32);
                read(&a, &mut ta as *mut _ as *mut _, 8);
                read(&b, &mut tb as *mut _ as *mut _, 8);
                out.push((tb - ta) as f64 / d.Frequency as f64 * 1000.0 / 20.0);
            }
            Ok(out)
        }
    }

    #[cfg(test)]
    /// Draw one frame into memory.
    pub fn render(&self, open: f32) -> Result<Vec<u8>> {
        unsafe {
            let t =
                texture(&self.device, self.w, self.h, 1, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, 0)?;
            let copy =
                texture(&self.device, self.w, self.h, 1, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0)?;
            let mut target = None;
            self.device.CreateRenderTargetView(&t, None, Some(&mut target))?;
            self.draw(target.as_ref().unwrap(), open);
            self.ctx.CopyResource(&copy, &t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut out = Vec::with_capacity((self.w * self.h * 4) as usize);
            for y in 0..self.h as usize {
                out.extend_from_slice(std::slice::from_raw_parts(
                    (m.pData as *const u8).add(y * m.RowPitch as usize),
                    self.w as usize * 4,
                ));
            }
            self.ctx.Unmap(&copy, 0);
            Ok(out)
        }
    }
}
