// CSV parsing for the bulk device import (T8): imei,name,plate,sim_phone,operator.
import type { DeviceInput } from '../api/types';
import { es } from '../i18n/es';

/** RFC 4180-ish parser: quoted fields, "" escapes, CRLF/LF, BOM; drops blank lines. */
export function parseCsv(text: string): string[][] {
  const src = text.startsWith('﻿') ? text.slice(1) : text;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = '';
  let quoted = false;
  let i = 0;
  const endRow = () => {
    row.push(field);
    field = '';
    if (!(row.length === 1 && row[0] === '')) rows.push(row);
    row = [];
  };
  while (i < src.length) {
    const ch = src[i]!;
    if (quoted) {
      if (ch === '"') {
        if (src[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        quoted = false;
      } else {
        field += ch;
      }
      i += 1;
      continue;
    }
    if (ch === '"') quoted = true;
    else if (ch === ',') {
      row.push(field);
      field = '';
    } else if (ch === '\n' || ch === '\r') {
      endRow();
      if (ch === '\r' && src[i + 1] === '\n') i += 1;
    } else field += ch;
    i += 1;
  }
  if (field !== '' || row.length > 0) endRow();
  return rows;
}

export function isValidImei(s: string): boolean {
  return /^\d{15}$/.test(s);
}

export interface ImportRow {
  /** 1-based line in the file */
  line: number;
  input: DeviceInput;
  errors: string[];
}

const HEADER = ['imei', 'name', 'plate', 'sim_phone', 'operator'];

export function parseDeviceImport(text: string): ImportRow[] {
  const rows = parseCsv(text);
  const first = rows[0]?.map((c) => c.trim().toLowerCase());
  const hasHeader = !!first && HEADER.every((h, i) => first[i] === h);
  const seen = new Set<string>();
  const out: ImportRow[] = [];
  rows.forEach((cells, idx) => {
    if (hasHeader && idx === 0) return;
    const c = cells.map((x) => x.trim());
    const input: DeviceInput = {
      imei: c[0] ?? '',
      name: c[1] ?? '',
      plate: c[2] ?? '',
      sim_phone: c[3] ?? '',
      operator: c[4] ?? '',
      notes: '',
    };
    const errors: string[] = [];
    if (c.length < HEADER.length) errors.push(es.devices.errors.columns);
    else {
      if (!isValidImei(input.imei)) errors.push(es.devices.errors.imei);
      else if (seen.has(input.imei)) errors.push(es.devices.errors.imeiDuplicate);
      if (!input.name) errors.push(es.devices.errors.name);
    }
    if (isValidImei(input.imei)) seen.add(input.imei);
    out.push({ line: idx + 1, input, errors });
  });
  return out;
}
