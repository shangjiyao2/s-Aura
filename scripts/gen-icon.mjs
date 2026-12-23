// Dev placeholder icon generator: writes a valid 32x32 32bpp ICO.
// Real branding icons are produced in T6-1 packaging.
import { writeFileSync, mkdirSync } from "fs";
import { dirname, resolve } from "path";
import { fileURLToPath } from "url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const out = resolve(root, "src-tauri/icons/icon.ico");
mkdirSync(dirname(out), { recursive: true });

const W = 32;
const H = 32;
const pixelBytes = W * H * 4;
const maskBytes = (W / 8) * H; // 1bpp AND mask
const bmpBytes = 40 + pixelBytes + maskBytes;

const buf = Buffer.alloc(6 + 16 + bmpBytes);
let o = 0;
// ICONDIR
buf.writeUInt16LE(0, o); o += 2; // reserved
buf.writeUInt16LE(1, o); o += 2; // type: icon
buf.writeUInt16LE(1, o); o += 2; // count
// ICONDIRENTRY
buf.writeUInt8(W, o++); // width
buf.writeUInt8(H, o++); // height
buf.writeUInt8(0, o++); // palette
buf.writeUInt8(0, o++); // reserved
buf.writeUInt16LE(1, o); o += 2; // planes
buf.writeUInt16LE(32, o); o += 2; // bpp
buf.writeUInt32LE(bmpBytes, o); o += 4;
buf.writeUInt32LE(22, o); o += 4; // offset
// BITMAPINFOHEADER
buf.writeUInt32LE(40, o); o += 4;
buf.writeInt32LE(W, o); o += 4;
buf.writeInt32LE(H * 2, o); o += 4; // XOR + AND
buf.writeUInt16LE(1, o); o += 2;
buf.writeUInt16LE(32, o); o += 2;
buf.writeUInt32LE(0, o); o += 4; // BI_RGB
buf.writeUInt32LE(pixelBytes + maskBytes, o); o += 4;
o += 16; // resolutions + colors, all zero

// Pixels (bottom-up, BGRA): aurora-ish diagonal gradient with rounded corners.
for (let y = H - 1; y >= 0; y--) {
  for (let x = 0; x < W; x++) {
    const t = (x + (H - 1 - y)) / (W + H - 2);
    const r = Math.round(0x6c + t * (0x3b - 0x6c));
    const g = Math.round(0x5c + t * (0xd5 - 0x5c));
    const b = Math.round(0xe7 + t * (0xc8 - 0xe7));
    const cx = Math.min(x, W - 1 - x);
    const cy = Math.min(H - 1 - y, y);
    const corner = cx < 6 && cy < 6 && Math.hypot(6 - cx, 6 - cy) > 6.5;
    buf.writeUInt8(corner ? 0 : b, o++);
    buf.writeUInt8(corner ? 0 : g, o++);
    buf.writeUInt8(corner ? 0 : r, o++);
    buf.writeUInt8(corner ? 0 : 0xff, o++);
  }
}
// AND mask: all zeros (opacity handled by alpha channel)
o += maskBytes;

writeFileSync(out, buf);
console.log(`wrote ${out} (${buf.length} bytes)`);
