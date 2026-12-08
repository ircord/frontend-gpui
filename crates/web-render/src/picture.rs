//! The painted picture and what changed in it.

/// The page as painted: `width * height * 4` bytes, B, G, R, A, rows top to
/// bottom, at device pixels. Colours are premultiplied by alpha, and areas
/// the page leaves unpainted (and video cut-outs) are fully transparent.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// Goes up by one with every paint that changed something.
    pub serial: u64,
}

impl Picture {
    /// The bytes of `rect`, rows top to bottom, for sending on only what
    /// changed.
    pub fn copy_rect(&self, rect: Damage) -> Vec<u8> {
        let mut out = Vec::with_capacity(rect.width as usize * rect.height as usize * 4);
        let stride = self.width as usize * 4;
        for row in rect.y..rect.y + rect.height {
            let start = row as usize * stride + rect.x as usize * 4;
            out.extend_from_slice(&self.bgra[start..start + rect.width as usize * 4]);
        }
        out
    }
}

/// A changed rectangle, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damage {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Side of the square tiles pictures are compared in.
const TILE: u32 = 32;

/// The rectangles where `new` differs from `old`, as a few rectangles of
/// whole tiles. Everything, if the sizes differ.
pub(crate) fn damage(old: &[u8], new: &[u8], width: u32, height: u32) -> Vec<Damage> {
    if old.len() != new.len() {
        return vec![Damage {
            x: 0,
            y: 0,
            width,
            height,
        }];
    }
    let columns = width.div_ceil(TILE);
    let rows = height.div_ceil(TILE);
    let stride = width as usize * 4;

    // Runs of changed tiles in each tile row, as (first column, last column).
    let mut runs: Vec<Vec<(u32, u32)>> = Vec::with_capacity(rows as usize);
    for tile_row in 0..rows {
        let y0 = tile_row * TILE;
        let y1 = (y0 + TILE).min(height);
        let mut row_runs: Vec<(u32, u32)> = Vec::new();
        for column in 0..columns {
            let x0 = (column * TILE) as usize * 4;
            let x1 = (((column + 1) * TILE).min(width)) as usize * 4;
            let changed = (y0..y1).any(|y| {
                let line = y as usize * stride;
                old[line + x0..line + x1] != new[line + x0..line + x1]
            });
            if changed {
                match row_runs.last_mut() {
                    Some((_, last)) if *last + 1 == column => *last = column,
                    _ => row_runs.push((column, column)),
                }
            }
        }
        runs.push(row_runs);
    }

    // Join runs with the same columns in consecutive rows.
    let mut out: Vec<Damage> = Vec::new();
    let mut open: Vec<((u32, u32), u32)> = Vec::new(); // (run, first row)
    for (row, row_runs) in runs.iter().enumerate() {
        let row = row as u32;
        let mut still_open = Vec::new();
        for (run, first) in open.drain(..) {
            if row_runs.contains(&run) {
                still_open.push((run, first));
            } else {
                out.push(tile_rect(run, first, row, width, height));
            }
        }
        for run in row_runs {
            if !still_open.iter().any(|(open_run, _)| open_run == run) {
                still_open.push((*run, row));
            }
        }
        open = still_open;
    }
    for (run, first) in open {
        out.push(tile_rect(run, first, rows, width, height));
    }
    out
}

fn tile_rect(run: (u32, u32), first_row: u32, end_row: u32, width: u32, height: u32) -> Damage {
    let x = run.0 * TILE;
    let y = first_row * TILE;
    Damage {
        x,
        y,
        width: ((run.1 + 1) * TILE).min(width) - x,
        height: (end_row * TILE).min(height) - y,
    }
}

/// vello_cpu paints premultiplied RGBA; the picture is BGRA.
pub(crate) fn rgba_to_bgra(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32) -> Vec<u8> {
        vec![0; (width * height * 4) as usize]
    }

    #[test]
    fn unchanged_pictures_have_no_damage() {
        let a = picture(100, 70);
        assert!(damage(&a, &a, 100, 70).is_empty());
    }

    #[test]
    fn a_changed_pixel_damages_its_tile() {
        let a = picture(100, 70);
        let mut b = a.clone();
        let at = (40 * 100 + 70) * 4; // x 70, y 40
        b[at] = 255;
        assert_eq!(
            damage(&a, &b, 100, 70),
            vec![Damage {
                x: 64,
                y: 32,
                width: 32,
                height: 32
            }]
        );
    }

    #[test]
    fn edge_tiles_are_cut_to_the_picture() {
        let a = picture(100, 70);
        let mut b = a.clone();
        let at = (69 * 100 + 99) * 4;
        b[at + 3] = 1;
        assert_eq!(
            damage(&a, &b, 100, 70),
            vec![Damage {
                x: 96,
                y: 64,
                width: 4,
                height: 6
            }]
        );
    }

    #[test]
    fn a_changed_block_is_one_rectangle() {
        let a = picture(128, 128);
        let mut b = a.clone();
        for y in 10..90 {
            for x in 5..70 {
                b[(y * 128 + x) * 4] = 9;
            }
        }
        assert_eq!(
            damage(&a, &b, 128, 128),
            vec![Damage {
                x: 0,
                y: 0,
                width: 96,
                height: 96
            }]
        );
    }

    #[test]
    fn a_resize_damages_everything() {
        assert_eq!(
            damage(&picture(2, 2), &picture(3, 3), 3, 3),
            vec![Damage {
                x: 0,
                y: 0,
                width: 3,
                height: 3
            }]
        );
    }

    #[test]
    fn copy_rect_takes_rows() {
        let mut p = Picture {
            width: 3,
            height: 2,
            bgra: (0..24).collect(),
            serial: 1,
        };
        p.serial += 1;
        let part = p.copy_rect(Damage {
            x: 1,
            y: 1,
            width: 2,
            height: 1,
        });
        assert_eq!(part, vec![16, 17, 18, 19, 20, 21, 22, 23]);
    }
}
