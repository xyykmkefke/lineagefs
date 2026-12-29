use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use texture_compressor::{encode_parallel, Effort, Format, ImageView, Settings};

pub const ATLAS_SIZE: u32 = 4096;
pub const TILE_SIZE: u32 = 64;
pub const ATLAS_MAGIC: &[u8; 8] = b"LFSATLAS";
pub const ATLAS_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct AtlasTileInput {
    pub file_id: u64,
    pub tile_index: u32,
    /// 64x64 RGBA8 pixels (row-major, top-left origin).
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AtlasTileMeta {
    pub file_id: u64,
    pub tile_index: u32,
    pub uv_rect: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct AtlasPayload {
    pub width: u32,
    pub height: u32,
    pub tile_size: u32,
    pub tiles: Vec<AtlasTileMeta>,
    /// BC7 blocks (16 bytes per 4x4 block), row-major.
    pub data: Vec<u8>,
}

impl AtlasPayload {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.tiles.len() * 16 + self.data.len());
        out.extend_from_slice(ATLAS_MAGIC);
        out.extend_from_slice(&ATLAS_VERSION.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.tile_size.to_le_bytes());
        out.extend_from_slice(&(self.tiles.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for t in &self.tiles {
            out.extend_from_slice(&t.file_id.to_le_bytes());
            out.extend_from_slice(&t.tile_index.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out.extend_from_slice(&self.data);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 32 || &bytes[..8] != ATLAS_MAGIC {
            return Err(anyhow!("invalid atlas magic"));
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        if version != ATLAS_VERSION {
            return Err(anyhow!("unsupported atlas version {version}"));
        }
        let width = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let height = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        let tile_size = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
        let tile_count = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
        let header_len = 32 + tile_count * 16;
        if bytes.len() < header_len {
            return Err(anyhow!("truncated atlas header"));
        }
        let mut tiles = Vec::with_capacity(tile_count);
        let mut off = 32;
        for _ in 0..tile_count {
            let file_id = u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap());
            let tile_index = u32::from_le_bytes(bytes[off + 8..off + 12].try_into().unwrap());
            let uv_rect = uv_rect_for(tile_index, width, tile_size);
            tiles.push(AtlasTileMeta {
                file_id,
                tile_index,
                uv_rect,
            });
            off += 16;
        }
        Ok(Self {
            width,
            height,
            tile_size,
            tiles,
            data: bytes[header_len..].to_vec(),
        })
    }

    pub fn bc7_bytes(&self) -> usize {
        self.data.len()
    }
}

pub fn uv_rect_for(tile_index: u32, atlas_size: u32, tile_size: u32) -> [f32; 4] {
    let per_row = (atlas_size / tile_size).max(1);
    let max_tiles = per_row * per_row;
    let idx = tile_index % max_tiles;
    let col = idx % per_row;
    let row = idx / per_row;
    let s = 1.0 / per_row as f32;
    [
        col as f32 * s,
        row as f32 * s,
        (col + 1) as f32 * s,
        (row + 1) as f32 * s,
    ]
}

/// Build the 4096x4096 BC7 macro atlas (16 MiB VRAM) from up to 4096 64x64 tiles.
pub fn build_atlas_payload(tiles: &[AtlasTileInput]) -> Result<AtlasPayload> {
    build_atlas_payload_sized(tiles, ATLAS_SIZE, TILE_SIZE)
}

pub fn build_atlas_payload_sized(
    tiles: &[AtlasTileInput],
    atlas_size: u32,
    tile_size: u32,
) -> Result<AtlasPayload> {
    if atlas_size == 0 || tile_size == 0 || atlas_size % tile_size != 0 {
        return Err(anyhow!("atlas_size must be a positive multiple of tile_size"));
    }
    let per_row = atlas_size / tile_size;
    let max_tiles = (per_row * per_row) as usize;
    let mut rgba = vec![0u8; (atlas_size * atlas_size * 4) as usize];
    // Fill with a dark placeholder tile.
    let placeholder = placeholder_tile(tile_size);
    for row in 0..per_row {
        for col in 0..per_row {
            blit_tile(&mut rgba, atlas_size, tile_size, col, row, &placeholder);
        }
    }
    let mut metas = Vec::new();
    for tile in tiles {
        let idx = tile.tile_index as usize;
        if idx >= max_tiles {
            continue;
        }
        if tile.rgba.len() != (tile_size * tile_size * 4) as usize {
            return Err(anyhow!(
                "tile {} has {} bytes, expected {}",
                tile.tile_index,
                tile.rgba.len(),
                tile_size * tile_size * 4
            ));
        }
        let col = (idx as u32) % per_row;
        let row = (idx as u32) / per_row;
        blit_tile(&mut rgba, atlas_size, tile_size, col, row, &tile.rgba);
        metas.push(AtlasTileMeta {
            file_id: tile.file_id,
            tile_index: tile.tile_index,
            uv_rect: uv_rect_for(tile.tile_index, atlas_size, tile_size),
        });
    }
    let settings = Settings::new(Format::Bc7, Effort::Fast);
    let view = ImageView::rgba8(&rgba, atlas_size, atlas_size, (atlas_size * 4) as usize)
        .map_err(|e| anyhow!("atlas image view: {e:?}"))?;
    let data = encode_parallel(view, &settings).map_err(|e| anyhow!("BC7 encode: {e:?}"))?;
    Ok(AtlasPayload {
        width: atlas_size,
        height: atlas_size,
        tile_size,
        tiles: metas,
        data,
    })
}

fn blit_tile(dst: &mut [u8], atlas_size: u32, tile_size: u32, col: u32, row: u32, tile: &[u8]) {
    let stride = (atlas_size * 4) as usize;
    let tile_stride = (tile_size * 4) as usize;
    let x0 = (col * tile_size * 4) as usize;
    let y0 = (row * tile_size) as usize;
    for y in 0..tile_size as usize {
        let src = y * tile_stride;
        let dst_off = (y0 + y) * stride + x0;
        dst[dst_off..dst_off + tile_stride].copy_from_slice(&tile[src..src + tile_stride]);
    }
}

fn placeholder_tile(size: u32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            let v = 22 + ((x + y) % 14) as u8;
            out[i] = v;
            out[i + 1] = v + 4;
            out[i + 2] = v + 10;
            out[i + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_roundtrip_and_bc7_size() {
        let mut tiles = Vec::new();
        for i in 0..4u32 {
            let mut rgba = vec![0u8; 64 * 64 * 4];
            for (p, px) in rgba.chunks_exact_mut(4).enumerate() {
                px[0] = (p % 255) as u8;
                px[1] = (i * 60) as u8;
                px[2] = 200;
                px[3] = 255;
            }
            tiles.push(AtlasTileInput {
                file_id: i as u64 + 1,
                tile_index: i,
                rgba,
            });
        }
        let payload = build_atlas_payload_sized(&tiles, 256, 64).unwrap();
        assert_eq!(payload.width, 256);
        assert_eq!(payload.tiles.len(), 4);
        // 256x256 BC7 = 64x64 blocks * 16 bytes = 65536 bytes.
        assert_eq!(payload.data.len(), 64 * 64 * 16);
        let bytes = payload.to_bytes();
        let parsed = AtlasPayload::from_bytes(&bytes).unwrap();
        assert_eq!(parsed.tiles.len(), 4);
        assert_eq!(parsed.data, payload.data);
        assert_eq!(parsed.tiles[0].uv_rect, [0.0, 0.0, 0.25, 0.25]);
    }
}
