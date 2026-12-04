use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::{Gray16, Gray32Float};
use tiff::tags::Tag;

pub fn write_synthetic_ome_tiff(path: &Path, nx: u32, ny: u32, nz: u32, nc: u32, nt: u32) {
    let file = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
    let ome_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><OME xmlns="http://www.openmicroscopy.org/Schemas/OME/2016-06"><Image ID="Image:0"><Pixels DimensionOrder="XYZCT" SizeX="{nx}" SizeY="{ny}" SizeZ="{nz}" SizeC="{nc}" SizeT="{nt}" PhysicalSizeX="0.25" PhysicalSizeY="0.25" PhysicalSizeZ="1.0" PhysicalSizeXUnit="um" TimeIncrement="0.5"><Channel ID="Channel:0" Name="GFP"/><Channel ID="Channel:1" Name="RFP"/></Pixels></Image></OME>"#
    );
    let mut first = true;
    for t in 0..nt {
        for c in 0..nc {
            for z in 0..nz {
                let mut plane = vec![0u16; (nx * ny) as usize];
                for y in 0..ny {
                    for x in 0..nx {
                        let v = ((t + 1) * 10000 + (c + 1) * 5000 + x * 40 + y * 20 + z * 80)
                            .min(65535) as u16;
                        plane[(y * nx + x) as usize] = v;
                    }
                }
                let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
                if first {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, ome_xml.as_str())
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    }
}

pub fn write_synthetic_imagej_hyperstack(path: &Path, nx: u32, ny: u32, nz: u32, nc: u32, nt: u32) {
    let file = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
    let total = nz * nc * nt;
    let desc = format!(
        "ImageJ=1.54f\nimages={total}\nchannels={nc}\nslices={nz}\nframes={nt}\nhyperstack=true\nunit=um\nspacing=0.75\nfinterval=2.0\n"
    );
    let mut first = true;
    for t in 0..nt {
        for z in 0..nz {
            for c in 0..nc {
                let mut plane = vec![0u16; (nx * ny) as usize];
                for y in 0..ny {
                    for x in 0..nx {
                        plane[(y * nx + x) as usize] =
                            ((t + 1) * 8000 + (c + 1) * 3000 + z * 100 + x * 10 + y * 5) as u16;
                    }
                }
                let mut img = enc.new_image::<Gray16>(nx, ny).unwrap();
                if first {
                    img.encoder()
                        .write_tag(Tag::ImageDescription, desc.as_str())
                        .unwrap();
                    first = false;
                }
                img.write_data(&plane).unwrap();
            }
        }
    }
}

pub fn write_synthetic_tiff_stack(
    dir: &Path,
    filename: &str,
    w: u32,
    h: u32,
    z_slices: u32,
) -> PathBuf {
    let path = dir.join(filename);
    let file = File::create(&path).unwrap();
    let mut encoder = TiffEncoder::new(BufWriter::new(file)).unwrap();
    for z in 0..z_slices {
        let mut pixels = vec![0u16; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let checker = ((x / 16) + (y / 16)) % 2 == 0;
                pixels[(y * w + x) as usize] = if checker {
                    40000 + (z as u16) * 200
                } else {
                    2000 + (z as u16) * 50
                };
            }
        }
        encoder.write_image::<Gray16>(w, h, &pixels).unwrap();
    }
    path
}

pub fn write_synthetic_tiff_dir_sequence(dir: &Path, nx: u32, ny: u32, nz: u32, nt: u32) {
    std::fs::create_dir_all(dir).unwrap();
    for t in 0..nt {
        let path = dir.join(format!("frame_t{t:03}.tif"));
        let file = File::create(&path).unwrap();
        let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
        for z in 0..nz {
            let mut plane = vec![0u16; (nx * ny) as usize];
            for y in 0..ny {
                for x in 0..nx {
                    plane[(y * nx + x) as usize] = ((t + 1) * 12000 + z * 500 + x * 20 + y) as u16;
                }
            }
            enc.write_image::<Gray16>(nx, ny, &plane).unwrap();
        }
    }
}

pub fn write_synthetic_float32_tiff_with_nan(path: &Path, nx: u32, ny: u32, nz: u32) {
    let file = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(file)).unwrap();
    for z in 0..nz {
        let mut plane = vec![0.0f32; (nx * ny) as usize];
        for y in 0..ny {
            for x in 0..nx {
                let idx = (y * nx + x) as usize;
                plane[idx] = if x == 0 && y == 0 && z == 0 {
                    f32::NAN
                } else if x == 1 && y == 0 && z == 0 {
                    f32::INFINITY
                } else if x == 2 && y == 0 && z == 0 {
                    f32::NEG_INFINITY
                } else {
                    -5.0 + (x as f32) * 0.5 + (y as f32) * 0.25 + (z as f32)
                };
            }
        }
        enc.write_image::<Gray32Float>(nx, ny, &plane).unwrap();
    }
}

pub fn write_synthetic_mrc_f32(path: &Path, nx: u32, ny: u32, nz: u32, nt: u32) {
    let mut hdr = [0u8; 1024];
    hdr[0..4].copy_from_slice(&(nx as i32).to_le_bytes());
    hdr[4..8].copy_from_slice(&(ny as i32).to_le_bytes());
    hdr[8..12].copy_from_slice(&((nz * nt) as i32).to_le_bytes());
    hdr[12..16].copy_from_slice(&2i32.to_le_bytes());
    hdr[28..32].copy_from_slice(&(nx as i32).to_le_bytes());
    hdr[32..36].copy_from_slice(&(ny as i32).to_le_bytes());
    hdr[36..40].copy_from_slice(&(nz as i32).to_le_bytes());
    hdr[40..44].copy_from_slice(&((nx as f32) * 500.0).to_le_bytes());
    hdr[44..48].copy_from_slice(&((ny as f32) * 500.0).to_le_bytes());
    hdr[48..52].copy_from_slice(&((nz as f32) * 500.0).to_le_bytes());
    hdr[88..92].copy_from_slice(&(if nt > 1 { 401i32 } else { 1i32 }).to_le_bytes());
    hdr[212] = 0x44;
    hdr[213] = 0x44;

    let mut file = BufWriter::new(File::create(path).unwrap());
    file.write_all(&hdr).unwrap();
    for t in 0..nt {
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let val = -10.0f32
                        + (x as f32)
                        + (y as f32) * 0.5
                        + (z as f32) * 2.0
                        + (t as f32) * 5.0;
                    file.write_all(&val.to_le_bytes()).unwrap();
                }
            }
        }
    }
    file.flush().unwrap();
}
