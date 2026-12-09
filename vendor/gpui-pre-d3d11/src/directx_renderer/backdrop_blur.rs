use std::slice;

use anyhow::{Context, Result};
use gpui::{BackdropBlur, Bounds, Corners, ScaledPixels, Size};
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
        D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
        ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
        ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
        ID3D11Texture2D, ID3D11VertexShader,
    },
    Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
};

use super::{
    DirectXRendererDevices, DirectXResources, create_constant_buffer, create_depth_stencil_state,
    create_fragment_shader, create_opaque_blend_state, create_vertex_shader,
    shader_resources::{ShaderModule, ShaderStage, shader_bytes},
    update_buffer,
};

const DOWNSAMPLE_FACTOR: u32 = 4;
// Keep the scene's instance/sprite/path SRVs, globals, batch constants and sampler intact.
const TEXTURE_SLOT: u32 = 4;
const CONSTANT_SLOT: u32 = 2;
const SAMPLER_SLOT: u32 = 1;

pub(super) struct BackdropBlurPipeline {
    downsample: BlurPass,
    gaussian: BlurPass,
    composite: BlurPass,
    params: Option<ID3D11Buffer>,
    blend_state: ID3D11BlendState,
    depth_stencil_state: ID3D11DepthStencilState,
    scratch: Option<BlurScratch>,
}

#[repr(C, align(16))]
struct BlurParams {
    sample_origin: [f32; 2],
    sample_size: [f32; 2],
    reduced_size: [f32; 2],
    step: [f32; 2],
    bounds: Bounds<ScaledPixels>,
    visible_bounds: Bounds<ScaledPixels>,
    corner_radii: Corners<ScaledPixels>,
    opacity: f32,
    _pad: [f32; 3],
}

// Match the six 16-byte registers in the HLSL BackdropParams buffer.
const _: () = assert!(std::mem::size_of::<BlurParams>() == 96);

impl BackdropBlurPipeline {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            downsample: BlurPass::new(device, ShaderModule::BackdropDownsample)?,
            gaussian: BlurPass::new(device, ShaderModule::BackdropGaussian)?,
            composite: BlurPass::new(device, ShaderModule::BackdropComposite)?,
            params: create_constant_buffer::<BlurParams>(device)?,
            blend_state: create_opaque_blend_state(device)?,
            depth_stencil_state: create_depth_stencil_state(
                device,
                D3D11_DEPTH_WRITE_MASK_ZERO,
                false,
            )?,
            scratch: None,
        })
    }

    pub(super) fn clear_scratch(&mut self) {
        self.scratch = None;
    }

    pub(super) fn draw(
        &mut self,
        devices: &DirectXRendererDevices,
        resources: &DirectXResources,
        sampler: &Option<ID3D11SamplerState>,
        blur: &BackdropBlur,
    ) -> Result<()> {
        if !blur.opacity.is_finite()
            || blur.opacity <= 0.0
            || !blur.radius.0.is_finite()
            || blur.radius.0 <= 0.0
        {
            return Ok(());
        }

        let context = &devices.device_context;
        let render_target = resources
            .render_target
            .as_ref()
            .context("render target missing")?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { render_target.GetDesc(&mut desc) };
        anyhow::ensure!(
            desc.SampleDesc.Count == 1,
            "backdrop blur requires a single-sample target"
        );

        let target_bounds = Bounds {
            origin: Default::default(),
            size: Size {
                width: ScaledPixels(desc.Width as f32),
                height: ScaledPixels(desc.Height as f32),
            },
        };
        let visible_bounds = blur
            .bounds
            .intersect(&blur.content_mask.bounds)
            .intersect(&target_bounds);
        if visible_bounds.is_empty() {
            return Ok(());
        }
        let Some(region) = capture_region(blur.sample_bounds(), desc.Width, desc.Height) else {
            return Ok(());
        };
        let sample_size = [region.right - region.left, region.bottom - region.top];
        let reduced_size = sample_size.map(|size| size.div_ceil(DOWNSAMPLE_FACTOR));
        self.ensure_scratch(&devices.device, &desc, sample_size)?;
        let scratch = self
            .scratch
            .as_ref()
            .context("backdrop blur scratch missing")?;
        let buffer = self
            .params
            .as_ref()
            .context("backdrop blur constants missing")?;

        // Map the entire padded capture onto the active reduced viewport. Using the actual
        // ratio for odd dimensions keeps Gaussian offsets in physical pixels.
        let sample_size = sample_size.map(|size| size as f32);
        let reduced_size = reduced_size.map(|size| size as f32);
        let tap_spacing = blur.radius.0 / 4.0;
        let mut params = BlurParams {
            sample_origin: [region.left as f32, region.top as f32],
            sample_size,
            reduced_size,
            step: [tap_spacing * reduced_size[0] / sample_size[0], 0.0],
            bounds: blur.bounds,
            visible_bounds,
            corner_radii: blur.corner_radii,
            opacity: blur.opacity.clamp(0.0, 1.0),
            _pad: [0.0; 3],
        };
        update_buffer(context, buffer, slice::from_ref(&params))?;

        // Restore the ordered scene pass even if the second constants upload fails. The
        // scene rasterizer already disables culling and scissoring, so leave it untouched.
        let _saved_state = SavedDrawState::new(context, resources);
        unsafe {
            context.OMSetRenderTargets(None, None);
            context.CopySubresourceRegion(
                &scratch.snapshot,
                0,
                0,
                0,
                0,
                render_target,
                0,
                Some(&region),
            );
            context.OMSetBlendState(&self.blend_state, None, 0xFFFFFFFF);
            context.OMSetDepthStencilState(&self.depth_stencil_state, 0);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetConstantBuffers(CONSTANT_SLOT, Some(slice::from_ref(&self.params)));
            context.PSSetConstantBuffers(CONSTANT_SLOT, Some(slice::from_ref(&self.params)));
            context.PSSetSamplers(SAMPLER_SLOT, Some(slice::from_ref(sampler)));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: reduced_size[0],
                Height: reduced_size[1],
                MaxDepth: 1.0,
                ..Default::default()
            }]));
        }
        self.downsample.draw(
            context,
            &scratch.ping.target,
            slice::from_ref(&scratch.snapshot_view),
        );
        self.gaussian.draw(
            context,
            &scratch.pong.target,
            slice::from_ref(&scratch.ping.view),
        );

        params.step = [0.0, tap_spacing * reduced_size[1] / sample_size[1]];
        update_buffer(context, buffer, slice::from_ref(&params))?;
        self.gaussian.draw(
            context,
            &scratch.ping.target,
            slice::from_ref(&scratch.pong.view),
        );

        unsafe { context.RSSetViewports(Some(slice::from_ref(&resources.viewport))) };
        self.composite.draw(
            context,
            &resources.render_target_view,
            &[scratch.snapshot_view.clone(), scratch.ping.view.clone()],
        );
        Ok(())
    }

    fn ensure_scratch(
        &mut self,
        device: &ID3D11Device,
        desc: &D3D11_TEXTURE2D_DESC,
        sample_size: [u32; 2],
    ) -> Result<()> {
        let capacity = self
            .scratch
            .as_ref()
            .filter(|scratch| scratch.format == desc.Format)
            .map_or([0, 0], |scratch| scratch.capacity);
        if capacity[0] < sample_size[0] || capacity[1] < sample_size[1] {
            // Grow up to the target size. Reuse these textures for smaller and differently
            // sized captures in subsequent batches without reading uncopied texels.
            let capacity = [
                capacity[0].max(sample_size[0].next_power_of_two().min(desc.Width)),
                capacity[1].max(sample_size[1].next_power_of_two().min(desc.Height)),
            ];
            self.scratch = Some(BlurScratch::new(device, capacity, desc.Format)?);
        }
        Ok(())
    }
}

/// Integer source box containing all the visible blur's padded sampling bounds.
fn capture_region(bounds: Bounds<ScaledPixels>, width: u32, height: u32) -> Option<D3D11_BOX> {
    let left = bounds.origin.x.0.floor().clamp(0.0, width as f32) as u32;
    let top = bounds.origin.y.0.floor().clamp(0.0, height as f32) as u32;
    let right = bounds.right().0.ceil().clamp(0.0, width as f32) as u32;
    let bottom = bounds.bottom().0.ceil().clamp(0.0, height as f32) as u32;
    (left < right && top < bottom).then_some(D3D11_BOX {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    })
}

struct BlurPass {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
}

impl BlurPass {
    fn new(device: &ID3D11Device, module: ShaderModule) -> Result<Self> {
        Ok(Self {
            vertex: create_vertex_shader(device, shader_bytes(module, ShaderStage::Vertex)?)?,
            fragment: create_fragment_shader(device, shader_bytes(module, ShaderStage::Fragment)?)?,
        })
    }

    fn draw(
        &self,
        context: &ID3D11DeviceContext,
        target: &Option<ID3D11RenderTargetView>,
        sources: &[Option<ID3D11ShaderResourceView>],
    ) {
        unsafe {
            // Detach the previous destination before using it as the next source. Clear
            // both of our SRV slots at the end so a later pass can write either texture.
            context.OMSetRenderTargets(Some(slice::from_ref(target)), None);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.fragment, None);
            context.PSSetShaderResources(TEXTURE_SLOT, Some(sources));
            context.Draw(4, 0);
            context.PSSetShaderResources(TEXTURE_SLOT, Some(&[None, None]));
        }
    }
}

struct BlurScratch {
    capacity: [u32; 2],
    format: DXGI_FORMAT,
    snapshot: ID3D11Texture2D,
    snapshot_view: Option<ID3D11ShaderResourceView>,
    ping: BlurTarget,
    pong: BlurTarget,
}

impl BlurScratch {
    fn new(device: &ID3D11Device, capacity: [u32; 2], format: DXGI_FORMAT) -> Result<Self> {
        let snapshot = create_texture(device, capacity, format, false)?;
        let snapshot_view = create_texture_view(device, &snapshot)?;
        let reduced_capacity = capacity.map(|size| size.div_ceil(DOWNSAMPLE_FACTOR));
        Ok(Self {
            capacity,
            format,
            snapshot,
            snapshot_view,
            ping: BlurTarget::new(device, reduced_capacity, format)?,
            pong: BlurTarget::new(device, reduced_capacity, format)?,
        })
    }
}

struct BlurTarget {
    // Both views retain the texture.
    target: Option<ID3D11RenderTargetView>,
    view: Option<ID3D11ShaderResourceView>,
}

impl BlurTarget {
    fn new(device: &ID3D11Device, size: [u32; 2], format: DXGI_FORMAT) -> Result<Self> {
        let texture = create_texture(device, size, format, true)?;
        let view = create_texture_view(device, &texture)?;
        let mut target = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut target))? };
        Ok(Self { target, view })
    }
}

fn create_texture(
    device: &ID3D11Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
    render_target: bool,
) -> Result<ID3D11Texture2D> {
    let bind_flags = if render_target {
        D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET
    } else {
        D3D11_BIND_SHADER_RESOURCE
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size[0],
        Height: size[1],
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind_flags.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
    texture.context("creating backdrop blur texture")
}

fn create_texture_view(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
) -> Result<Option<ID3D11ShaderResourceView>> {
    let mut view = None;
    unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view))? };
    Ok(view)
}

struct SavedDrawState<'a> {
    context: &'a ID3D11DeviceContext,
    resources: &'a DirectXResources,
    viewport: D3D11_VIEWPORT,
    blend_state: Option<ID3D11BlendState>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    depth_stencil_state: Option<ID3D11DepthStencilState>,
    stencil_ref: u32,
}

impl<'a> SavedDrawState<'a> {
    fn new(context: &'a ID3D11DeviceContext, resources: &'a DirectXResources) -> Self {
        let mut state = Self {
            context,
            resources,
            viewport: resources.viewport,
            blend_state: None,
            blend_factor: [0.0; 4],
            sample_mask: 0,
            depth_stencil_state: None,
            stencil_ref: 0,
        };
        unsafe {
            let mut viewport_count = 1;
            context.RSGetViewports(&mut viewport_count, Some(&mut state.viewport));
            context.OMGetBlendState(
                Some(&mut state.blend_state),
                Some(&mut state.blend_factor),
                Some(&mut state.sample_mask),
            );
            context.OMGetDepthStencilState(
                Some(&mut state.depth_stencil_state),
                Some(&mut state.stencil_ref),
            );
        }
        state
    }
}

impl Drop for SavedDrawState<'_> {
    fn drop(&mut self) {
        unsafe {
            self.context
                .PSSetShaderResources(TEXTURE_SLOT, Some(&[None, None]));
            self.context
                .VSSetConstantBuffers(CONSTANT_SLOT, Some(&[None]));
            self.context
                .PSSetConstantBuffers(CONSTANT_SLOT, Some(&[None]));
            self.context.PSSetSamplers(SAMPLER_SLOT, Some(&[None]));
            self.context.OMSetRenderTargets(
                Some(slice::from_ref(&self.resources.render_target_view)),
                self.resources.depth_stencil_view.as_ref(),
            );
            self.context
                .RSSetViewports(Some(slice::from_ref(&self.viewport)));
            self.context.OMSetBlendState(
                self.blend_state.as_ref(),
                Some(&self.blend_factor),
                self.sample_mask,
            );
            self.context
                .OMSetDepthStencilState(self.depth_stencil_state.as_ref(), self.stencil_ref);
        }
    }
}
