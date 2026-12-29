use anyhow::Result;
use clap::Parser;
use lineagefs_core::model::GpuCardInstance;
use lineagefs_gpu::{
    build_bezier_arc, build_island_overlay, Camera, FrameInput, LightTableRenderer, VRAM_CAP_BYTES,
};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value_t = 100_000)]
    instances: usize,
    #[arg(long, default_value_t = 120)]
    frames: usize,
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let mut renderer = LightTableRenderer::new_headless(args.width, args.height)?;
    let mut instances = Vec::with_capacity(args.instances);
    for i in 0..args.instances {
        let col = (i % 256) as f32;
        let row = (i / 256) as f32;
        instances.push(GpuCardInstance {
            world_pos: [col * 110.0, row * 86.0],
            card_size: [96.0, 72.0],
            atlas_uv_rect: [0.0, 0.0, 1.0 / 64.0, 1.0 / 64.0],
            stack_depth: if i % 7 == 0 { 3 } else { 1 },
            highlight_state: if i == 42 { 2 } else if i == 43 { 3 } else { 0 },
            _padding: [i as u32, (i >> 32) as u32],
        });
    }
    let arcs = build_bezier_arc([0.0, 0.0], [900.0, 420.0], [0.961, 0.620, 0.043, 1.0], 2.0);
    let islands = build_island_overlay(
        &[(-200.0, -200.0), (30000.0, -200.0), (30000.0, 30000.0), (-200.0, 30000.0)],
        [0.1, 0.2, 0.3, 0.04],
        [0.3, 0.4, 0.5, 0.35],
        2.0,
    );
    let mut cpu = Vec::with_capacity(args.frames);
    let mut gpu = Vec::with_capacity(args.frames);
    let mut last = None;
    for f in 0..args.frames {
        let t = f as f32 / args.frames.max(1) as f32;
        let zoom = 0.18 + 0.42 * (0.5 - (t - 0.5).abs()) * 2.0;
        let input = FrameInput {
            camera: Camera {
                center_x: 14000.0 + (t * 400.0),
                center_y: 14000.0,
                zoom,
            },
            instances: &instances,
            island_vertices: &islands,
            arc_vertices: &arcs,
            diff: None,
            time: t,
            lod: zoom,
        };
        let stats = renderer.render_frame(&input)?;
        cpu.push(stats.cpu_ms);
        if let Some(g) = stats.gpu_ms {
            gpu.push(g);
        }
        last = Some(stats);
    }
    let avg_cpu = cpu.iter().sum::<f64>() / cpu.len() as f64;
    let mut sorted_cpu = cpu.clone();
    sorted_cpu.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95_cpu = sorted_cpu[((sorted_cpu.len() as f64 * 0.95) as usize).min(sorted_cpu.len() - 1)];
    let avg_gpu = if gpu.is_empty() {
        None
    } else {
        Some(gpu.iter().sum::<f64>() / gpu.len() as f64)
    };
    let mut sorted_gpu = gpu.clone();
    sorted_gpu.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95_gpu = if sorted_gpu.is_empty() {
        None
    } else {
        Some(sorted_gpu[((sorted_gpu.len() as f64 * 0.95) as usize).min(sorted_gpu.len() - 1)])
    };
    let last = last.unwrap();
    let report = serde_json::json!({
        "instances": args.instances,
        "frames": args.frames,
        "resolution": [args.width, args.height],
        "avg_cpu_ms": avg_cpu,
        "p95_cpu_ms": p95_cpu,
        "avg_gpu_ms": avg_gpu,
        "p95_gpu_ms": p95_gpu,
        "avg_fps_cpu": 1000.0 / avg_cpu,
        "avg_fps_gpu": avg_gpu.map(|g| 1000.0 / g),
        "vram_bytes": last.vram_bytes,
        "vram_mb": last.vram_bytes as f64 / (1024.0 * 1024.0),
        "vram_cap_bytes": VRAM_CAP_BYTES,
        "bc7": last.bc7,
        "timestamp_query": last.timestamp_query
    });
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "{} instances @ {}x{}: cpu avg {:.2}ms p95 {:.2}ms ({:.1} fps) | gpu avg {:?} p95 {:?} | vram {:.1} MB / 384 MB | bc7={} ts={}",
            args.instances,
            args.width,
            args.height,
            avg_cpu,
            p95_cpu,
            1000.0 / avg_cpu,
            avg_gpu,
            p95_gpu,
            last.vram_bytes as f64 / (1024.0 * 1024.0),
            last.bc7,
            last.timestamp_query
        );
    }
    Ok(())
}
