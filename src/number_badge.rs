// Draw a decimal label on network-order ARGB artwork at either panel resolution.
pub fn paint(pixels: &mut [u8], size: usize, number: usize) {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 1, 1, 1],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let label = number.to_string();
    let width = label.len() * 4 + 1;
    let scale = (size / width).min(size / 10).max(1);
    for y in 0..(7 * scale).min(size) {
        for x in 0..(width * scale).min(size) {
            let cell = x / scale;
            let row = y / scale;
            let lit = cell > 0 && (1..=5).contains(&row) && {
                let col = (cell - 1) % 4;
                col < 3
                    && label
                        .as_bytes()
                        .get((cell - 1) / 4)
                        .is_some_and(|c| DIGITS[(c - b'0') as usize][row - 1] & (4 >> col) != 0)
            };
            let start = 4 * (y * size + x);
            pixels[start..start + 4].copy_from_slice(if lit {
                &[255, 255, 255, 255]
            } else {
                &[255, 16, 35, 50]
            });
        }
    }
}
