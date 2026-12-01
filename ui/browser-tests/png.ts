import { inflateSync } from 'node:zlib';

export type Rgb = [number, number, number];

export type Picture = {
  width: number;
  height: number;
  at(x: number, y: number): Rgb;
};

const SIGNATURE_LENGTH = 8;
const CHUNK_OVERHEAD = 12;
const COLOR_TYPE_RGB = 2;
const COLOR_TYPE_RGBA = 6;
const MAX_FILTER = 4;

function paeth(left: number, up: number, upLeft: number): number {
  const estimate = left + up - upLeft;
  const toLeft = Math.abs(estimate - left);
  const toUp = Math.abs(estimate - up);
  const toUpLeft = Math.abs(estimate - upLeft);
  if (toLeft <= toUp && toLeft <= toUpLeft) return left;
  return toUp <= toUpLeft ? up : upLeft;
}

export function decodePng(bytes: Buffer): Picture {
  let width = 0;
  let height = 0;
  let channels = 0;
  const data: Buffer[] = [];
  for (let offset = SIGNATURE_LENGTH; offset < bytes.length; ) {
    const length = bytes.readUInt32BE(offset);
    const type = bytes.toString('ascii', offset + 4, offset + 8);
    const body = bytes.subarray(offset + 8, offset + 8 + length);
    if (type === 'IHDR') {
      width = body.readUInt32BE(0);
      height = body.readUInt32BE(4);
      if (body[8] !== 8 || body[12] !== 0) throw new Error('only 8-bit non-interlaced PNG is read');
      if (body[9] === COLOR_TYPE_RGB) channels = 3;
      else if (body[9] === COLOR_TYPE_RGBA) channels = 4;
      else throw new Error(`PNG colour type ${body[9]} is not read`);
    }
    if (type === 'IDAT') data.push(body);
    offset += length + CHUNK_OVERHEAD;
  }
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * channels;
  const pixels = Buffer.alloc(stride * height);
  for (let row = 0; row < height; row += 1) {
    const filter = raw[row * (stride + 1)];
    if (filter > MAX_FILTER) throw new Error(`PNG filter ${filter} on row ${row} is not read`);
    for (let column = 0; column < stride; column += 1) {
      const value = raw[row * (stride + 1) + 1 + column];
      const left = column >= channels ? pixels[row * stride + column - channels] : 0;
      const up = row > 0 ? pixels[(row - 1) * stride + column] : 0;
      const upLeft = row > 0 && column >= channels ? pixels[(row - 1) * stride + column - channels] : 0;
      const predictor = [0, left, up, (left + up) >> 1, paeth(left, up, upLeft)][filter];
      pixels[row * stride + column] = (value + predictor) & 0xff;
    }
  }
  return {
    width,
    height,
    at: (x, y) => {
      const start = y * stride + x * channels;
      return [pixels[start], pixels[start + 1], pixels[start + 2]];
    },
  };
}
