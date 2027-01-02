import type {
  BBoxInput,
  DirectionName,
  OverlapMode,
  RegionOptionsInput,
} from "./boxselect_core.js";

export type PdfInput = Uint8Array | ArrayBuffer | ArrayBufferView | Blob;
export type WasmSource =
  | URL
  | string
  | Response
  | Uint8Array
  | ArrayBuffer
  | ArrayBufferView
  | Blob
  | WebAssembly.Module;

export type PdfColor = number | number[] | string | null;

export interface OpenOptions {
  password?: string;
  words?: boolean;
}

export interface PdfWord {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  text: string;
  font: string | null;
  size: number | null;
  bold: boolean | null;
  italic: boolean | null;
  color: PdfColor;
  isOcr: boolean;
  splitLeft: boolean;
  direction: "ltr" | "rtl" | "vertical";
  underline: boolean;
  strike: boolean;
  highlight: boolean;
}

export interface PdfLine {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  linewidth: number;
  stroked: boolean;
  strokeColor: PdfColor;
  source: string;
}

export interface PdfRect {
  x0: number;
  top: number;
  x1: number;
  bottom: number;
  linewidth: number;
  stroked: boolean;
  filled: boolean;
  strokeColor: PdfColor;
  fillColor: PdfColor;
}

export class RenderedImage {
  readonly width: number;
  readonly height: number;
  readonly data: Uint8Array;
  toCanvas(): HTMLCanvasElement;
  png(): Uint8Array;
}

export class PdfMatch {
  readonly page: PdfPage;
  readonly index: number;
  readonly kind: string;
  readonly bbox: number[];
  readonly text: string | undefined;
  readonly font: string | undefined;
  readonly size: number | undefined;
  readonly bold: boolean | undefined;
  readonly italic: boolean | undefined;
  readonly color: string | undefined;
  readonly strokeColor: string | undefined;
  readonly filled: boolean | undefined;
  readonly stroked: boolean | undefined;
  readonly linewidth: number | undefined;
  readonly source: string | undefined;
  readonly direction: string | undefined;
  readonly confidence: number | undefined;
  readonly attrs: Record<string, unknown>;
  readonly element: Record<string, unknown>;
  directionRegion(direction: DirectionName, options?: RegionOptionsInput): PdfRegion;
  below(options?: RegionOptionsInput): PdfRegion;
  above(options?: RegionOptionsInput): PdfRegion;
  left(options?: RegionOptionsInput): PdfRegion;
  right(options?: RegionOptionsInput): PdfRegion;
  render(dpi?: number): RenderedImage;
  free(): void;
}

export class PdfRegion {
  readonly page: PdfPage;
  readonly bbox: number[];
  readonly sourceIdx: number | undefined;
  readonly endpointIdx: number | undefined;
  expand(top?: number, bottom?: number, left?: number, right?: number): PdfRegion;
  selectIndices(query: string, overlap?: OverlapMode): Uint32Array;
  find(query: string, overlap?: OverlapMode): PdfMatch | undefined;
  findAll(query: string, overlap?: OverlapMode): PdfMatch[];
  directionFromIndex(
    direction: DirectionName,
    sourceIdx: number,
    options?: RegionOptionsInput,
    overlap?: OverlapMode,
  ): PdfRegion | undefined;
  render(dpi?: number): RenderedImage;
  free(): void;
}

export class PdfPage {
  readonly width: number;
  readonly height: number;
  readonly length: number;
  readonly bbox: readonly [number, number, number, number];
  readonly words: PdfWord[];
  readonly lines: PdfLine[];
  readonly rects: PdfRect[];
  selectIndices(query: string): Uint32Array;
  selectIn(bbox: BBoxInput, query: string, overlap?: OverlapMode): Uint32Array;
  find(query: string): PdfMatch | undefined;
  findAll(query: string): PdfMatch[];
  directionFromIndex(
    direction: DirectionName,
    sourceIdx: number,
    options?: RegionOptionsInput,
  ): PdfRegion | undefined;
  render(dpi?: number): RenderedImage;
  renderArea(bbox: BBoxInput, dpi?: number): RenderedImage;
  free(): void;
}

export class PdfDocument {
  readonly pageCount: number;
  page(index: number): PdfPage;
  close(): void;
  free(): void;
}

export function initPdf(source?: WasmSource | Promise<WasmSource>): Promise<WebAssembly.Module>;
export function open(input: PdfInput, options?: OpenOptions): Promise<PdfDocument>;
