import zlib from 'node:zlib';

const PNG_SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

const CRC_TABLE = new Uint32Array(256);
for (let n = 0; n < 256; n++) {
  let c = n;
  for (let k = 0; k < 8; k++) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC_TABLE[n] = c >>> 0;
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function paethPredictor(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

/**
 * Decodes an 8-bit non-interlaced PNG (color type 2 RGB or 6 RGBA) into RGBA Uint8Array.
 */
export function decodePng(buffer) {
  if (!Buffer.isBuffer(buffer)) buffer = Buffer.from(buffer);
  if (buffer.length < 8 || !buffer.subarray(0, 8).equals(PNG_SIGNATURE)) {
    throw new Error('Invalid PNG signature');
  }

  let offset = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  let interlace = 0;
  const idatChunks = [];

  while (offset + 8 <= buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString('ascii', offset + 4, offset + 8);
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    if (dataEnd + 4 > buffer.length) throw new Error(`Truncated PNG chunk: ${type}`);
    const data = buffer.subarray(dataStart, dataEnd);

    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
      const compression = data[10];
      const filter = data[11];
      interlace = data[12];
      if (bitDepth !== 8) throw new Error(`Unsupported PNG bitDepth: ${bitDepth}`);
      if (colorType !== 2 && colorType !== 6) {
        throw new Error(`Unsupported PNG colorType: ${colorType}`);
      }
      if (compression !== 0 || filter !== 0 || interlace !== 0) {
        throw new Error(`Unsupported PNG format (c=${compression}, f=${filter}, i=${interlace})`);
      }
    } else if (type === 'IDAT') {
      idatChunks.push(data);
    } else if (type === 'IEND') {
      break;
    }

    offset = dataEnd + 4;
  }

  if (width === 0 || height === 0) throw new Error('Missing IHDR chunk');
  const bpp = colorType === 6 ? 4 : 3;
  const stride = width * bpp;
  const raw = zlib.inflateSync(Buffer.concat(idatChunks));
  if (raw.length < height * (stride + 1)) {
    throw new Error(`Inflated PNG too small: ${raw.length} < ${height * (stride + 1)}`);
  }

  const recon = new Uint8Array(height * stride);
  for (let y = 0; y < height; y++) {
    const rowStart = y * (stride + 1);
    const filterType = raw[rowStart];
    const outRow = y * stride;
    const prevRow = (y - 1) * stride;

    for (let x = 0; x < stride; x++) {
      const val = raw[rowStart + 1 + x];
      const a = x >= bpp ? recon[outRow + x - bpp] : 0;
      const b = y > 0 ? recon[prevRow + x] : 0;
      const c = y > 0 && x >= bpp ? recon[prevRow + x - bpp] : 0;
      let out = val;
      if (filterType === 1) out = (val + a) & 0xff;
      else if (filterType === 2) out = (val + b) & 0xff;
      else if (filterType === 3) out = (val + ((a + b) >> 1)) & 0xff;
      else if (filterType === 4) out = (val + paethPredictor(a, b, c)) & 0xff;
      else if (filterType !== 0) throw new Error(`Unknown PNG filter type: ${filterType}`);
      recon[outRow + x] = out;
    }
  }

  if (colorType === 6) {
    return { width, height, rgba: recon };
  }

  const rgba = new Uint8Array(width * height * 4);
  for (let i = 0, j = 0; i < recon.length; i += 3, j += 4) {
    rgba[j] = recon[i];
    rgba[j + 1] = recon[i + 1];
    rgba[j + 2] = recon[i + 2];
    rgba[j + 3] = 255;
  }
  return { width, height, rgba };
}

function makeChunk(type, data) {
  const typeBuf = Buffer.from(type, 'ascii');
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

/**
 * Encodes an 8-bit RGBA Uint8Array into a valid PNG Buffer (color type 6, filter 0).
 */
export function encodePng(width, height, rgba) {
  const stride = width * 4;
  const raw = Buffer.alloc(height * (stride + 1));
  for (let y = 0; y < height; y++) {
    const rawRow = y * (stride + 1);
    raw[rawRow] = 0;
    raw.set(rgba.subarray(y * stride, (y + 1) * stride), rawRow + 1);
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0; // compression
  ihdr[11] = 0; // filter
  ihdr[12] = 0; // interlace

  const idat = zlib.deflateSync(raw);
  return Buffer.concat([
    PNG_SIGNATURE,
    makeChunk('IHDR', ihdr),
    makeChunk('IDAT', idat),
    makeChunk('IEND', Buffer.alloc(0)),
  ]);
}

export function measureRect(img, rect) {
  const x0 = Math.max(0, Math.floor(rect.x));
  const y0 = Math.max(0, Math.floor(rect.y));
  const x1 = Math.min(img.width, Math.ceil(rect.x + rect.w));
  const y1 = Math.min(img.height, Math.ceil(rect.y + rect.h));
  let count = 0;
  let sumR = 0;
  let sumG = 0;
  let sumB = 0;
  let sumA = 0;
  let maxA = 0;
  let minA = 255;
  let maxR = 0;
  let maxG = 0;
  let maxB = 0;
  for (let y = y0; y < y1; y++) {
    for (let x = x0; x < x1; x++) {
      const idx = (y * img.width + x) * 4;
      const r = img.rgba[idx];
      const g = img.rgba[idx + 1];
      const b = img.rgba[idx + 2];
      const a = img.rgba[idx + 3];
      sumR += r;
      sumG += g;
      sumB += b;
      sumA += a;
      if (a > maxA) maxA = a;
      if (a < minA) minA = a;
      if (r > maxR) maxR = r;
      if (g > maxG) maxG = g;
      if (b > maxB) maxB = b;
      count++;
    }
  }
  if (count === 0) return { count: 0 };
  return {
    count,
    meanR: +(sumR / count).toFixed(2),
    meanG: +(sumG / count).toFixed(2),
    meanB: +(sumB / count).toFixed(2),
    meanA: +(sumA / count).toFixed(2),
    maxR,
    maxG,
    maxB,
    minA,
    maxA,
  };
}

/**
 * Compares two RGBA images inside `rect` (physical px) and searches shift [-3..+3].
 */
export function compareRegions(imgA, imgB, rect) {
  const maxW = Math.min(imgA.width, imgB.width);
  const maxH = Math.min(imgA.height, imgB.height);
  const x0 = Math.max(0, Math.floor(rect.x));
  const y0 = Math.max(0, Math.floor(rect.y));
  const x1 = Math.min(maxW, Math.ceil(rect.x + rect.w));
  const y1 = Math.min(maxH, Math.ceil(rect.y + rect.h));
  const w = Math.max(0, x1 - x0);
  const h = Math.max(0, y1 - y0);

  let sumR = 0;
  let sumG = 0;
  let sumB = 0;
  let sumA = 0;
  let maxDiff = 0;
  const diffRgba = new Uint8Array(w * h * 4);
  const count = w * h;

  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const idxA = ((y0 + y) * imgA.width + (x0 + x)) * 4;
      const idxB = ((y0 + y) * imgB.width + (x0 + x)) * 4;
      const dr = Math.abs(imgA.rgba[idxA] - imgB.rgba[idxB]);
      const dg = Math.abs(imgA.rgba[idxA + 1] - imgB.rgba[idxB + 1]);
      const db = Math.abs(imgA.rgba[idxA + 2] - imgB.rgba[idxB + 2]);
      const da = Math.abs(imgA.rgba[idxA + 3] - imgB.rgba[idxB + 3]);
      sumR += dr;
      sumG += dg;
      sumB += db;
      sumA += da;
      const m = Math.max(dr, dg, db, da);
      if (m > maxDiff) maxDiff = m;

      const dIdx = (y * w + x) * 4;
      diffRgba[dIdx] = Math.min(255, dr * 5);
      diffRgba[dIdx + 1] = Math.min(255, dg * 5);
      diffRgba[dIdx + 2] = Math.min(255, db * 5);
      diffRgba[dIdx + 3] = 255;
    }
  }

  // Search integer alignment shift [-3..+3] over inset interior to prevent edge clamping bias
  const inset = 3;
  let bestDx = 0;
  let bestDy = 0;
  let bestScore = Infinity;

  if (w > inset * 2 && h > inset * 2) {
    for (let dy = -3; dy <= 3; dy++) {
      for (let dx = -3; dx <= 3; dx++) {
        let score = 0;
        let samples = 0;
        for (let y = inset; y < h - inset; y++) {
          for (let x = inset; x < w - inset; x++) {
            const idxA = ((y0 + y) * imgA.width + (x0 + x)) * 4;
            const idxB = ((y0 + y + dy) * imgB.width + (x0 + x + dx)) * 4;
            score +=
              Math.abs(imgA.rgba[idxA] - imgB.rgba[idxB]) +
              Math.abs(imgA.rgba[idxA + 1] - imgB.rgba[idxB + 1]) +
              Math.abs(imgA.rgba[idxA + 2] - imgB.rgba[idxB + 2]) +
              Math.abs(imgA.rgba[idxA + 3] - imgB.rgba[idxB + 3]);
            samples += 4;
          }
        }
        const avg = samples > 0 ? score / samples : Infinity;
        if (avg < bestScore - 1e-6 || (Math.abs(avg - bestScore) <= 1e-6 && Math.abs(dx) + Math.abs(dy) < Math.abs(bestDx) + Math.abs(bestDy))) {
          bestScore = avg;
          bestDx = dx;
          bestDy = dy;
        }
      }
    }
  }

  return {
    width: w,
    height: h,
    meanR: count ? +(sumR / count).toFixed(3) : 0,
    meanG: count ? +(sumG / count).toFixed(3) : 0,
    meanB: count ? +(sumB / count).toFixed(3) : 0,
    meanA: count ? +(sumA / count).toFixed(3) : 0,
    meanAll: count ? +((sumR + sumG + sumB + sumA) / (count * 4)).toFixed(3) : 0,
    maxDiff,
    bestDx,
    bestDy,
    bestScore: +bestScore.toFixed(3),
    diffRgba,
  };
}
