import { describe, expect, it } from 'vitest';
import { es } from '../i18n/es';
import { isValidImei, parseCsv, parseDeviceImport } from './csv';

describe('parseCsv', () => {
  it('handles quotes, embedded commas, escaped quotes, CRLF, BOM and blank lines', () => {
    const text = '﻿a,b\r\n"x, y","say ""hi"""\r\n\r\nlast,\n';
    expect(parseCsv(text)).toEqual([
      ['a', 'b'],
      ['x, y', 'say "hi"'],
      ['last', ''],
    ]);
  });
});

describe('IMEI', () => {
  it('requires exactly 15 digits', () => {
    expect(isValidImei('860000000000001')).toBe(true);
    expect(isValidImei('86000000000000')).toBe(false);
    expect(isValidImei('8600000000000012')).toBe(false);
    expect(isValidImei('86000000000000A')).toBe(false);
    expect(isValidImei(' 860000000000001 ')).toBe(false);
  });
});

describe('parseDeviceImport', () => {
  it('parses rows with a header and reports per-row errors with line numbers', () => {
    const text = [
      'imei,name,plate,sim_phone,operator',
      '860000000000001,Camión 01,1234-ABC,+59170000001,Entel',
      '12345,Camión 02,2222-BCD,+59170000002,Tigo',
      '860000000000003,,3333-CDE,+59170000003,Viva',
      '860000000000001,Duplicado,4444-DEF,+59170000004,Entel',
      '860000000000005,Solo dos',
    ].join('\n');
    const rows = parseDeviceImport(text);
    expect(rows).toHaveLength(5);
    expect(rows[0]).toEqual({
      line: 2,
      input: { imei: '860000000000001', name: 'Camión 01', plate: '1234-ABC', sim_phone: '+59170000001', operator: 'Entel', notes: '' },
      errors: [],
    });
    expect(rows[1]).toMatchObject({ line: 3, errors: [es.devices.errors.imei] });
    expect(rows[2]).toMatchObject({ line: 4, errors: [es.devices.errors.name] });
    expect(rows[3]).toMatchObject({ line: 5, errors: [es.devices.errors.imeiDuplicate] });
    expect(rows[4]).toMatchObject({ line: 6, errors: [es.devices.errors.columns] });
  });

  it('works without a header and trims cells', () => {
    const rows = parseDeviceImport(' 860000000000009 , Bus 9 ,9-ZZZ, +59170000009 ,Entel');
    expect(rows).toEqual([
      {
        line: 1,
        input: { imei: '860000000000009', name: 'Bus 9', plate: '9-ZZZ', sim_phone: '+59170000009', operator: 'Entel', notes: '' },
        errors: [],
      },
    ]);
  });
});
