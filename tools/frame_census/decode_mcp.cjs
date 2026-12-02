// Roblox's R0FL reader emits assignments through ExecStatement. Consume only known
// data records. Never pass those assignments, labels, or the HTML viewer to a JS engine.
'use strict';
const fs = require('node:fs');
const crypto = require('node:crypto');
const vm = require('node:vm');
const zlib = require('node:zlib');

const limit = 128 * 1024 * 1024;
const decoderHash = '36a8c16e84cbc9a57381154227a74072ba471c752dd62167a3db4df918f85e46';
const memoryOnly = process.argv[2] === 'memory';
const data = { GeneralInfo: {}, TimerInfo: [], ThreadClobbered: [], Frames: [] };

function required(ok, reason) {
  if (!ok) throw new Error(reason);
}

function number(token) {
  const s = token.trim();
  required(/^(?:[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?|0x[\da-f]+)n?$/i.test(s), 'Invalid numeric record');
  const n = Number(s.replace(/n$/, ''));
  required(Number.isFinite(n), 'Invalid numeric value');
  return n;
}

function numbers(row) {
  if (row === '') return [];
  return row.replace(/,$/, '').split(',').map(number);
}

function eventRows(body, frame, kind, types) {
  // The pinned decoder writes one thread per line. Timestamp arrays carry their scale.
  return body.trim().split('\n').map((line, thread) => {
    if (kind !== 'ts') {
      const m = /^\[([^\]]*)\],$/.exec(line);
      required(m, 'Incomplete thread array');
      return numbers(m[1]);
    }
    const m = /^MakeTimes(Type|Extra)\(([^,]+),(?:([^,]+),)?S\.tt(\d+)\[(\d+)\],\[([^\]]*)\]\),$/.exec(line);
    required(m && Number(m[4]) === frame && Number(m[5]) === thread && types?.[thread], 'Incomplete timestamp table');
    const scale = number(m[2]);
    const extra = m[1] === 'Extra' ? number(m[3]) : scale;
    const times = numbers(m[6]);
    required(times.length === types[thread].length, 'Incomplete thread timestamps');
    return times.map((t, i) => types[thread][i] === 4 ? t * extra : t * scale);
  });
}

let pending = {};
let count;
let statementsSize = 0;
function accept(statement) {
  statementsSize += statement.length;
  required(statementsSize <= 384 * 1024 * 1024, 'Decoded capture exceeds size limit');
  const text = statement.trim();
  if (text.startsWith('Frames = Array(')) {
    const m = /^Frames = Array\((\d+)\);$/.exec(text);
    required(m && +m[1] > 0 && +m[1] <= 100000, 'Invalid frame count');
    count = Number(m[1]);
  } else if (text.startsWith('GeneralInfo = {')) {
    const m = /(?:^|[,{])\s*"PlaceId"\s*:\s*"?(\d+)"?\s*[,}]/.exec(text);
    if (m) data.GeneralInfo.PlaceId = m[1];
  } else if (text.startsWith('ThreadClobbered = [') || text.startsWith('ThreadGpu = [')) {
    const m = /^(ThreadClobbered|ThreadGpu) = \[([^\]]*)\];$/.exec(text);
    required(m, 'Malformed thread status');
    data[m[1]] = numbers(m[2]);
  } else if (!memoryOnly && text.startsWith('ThreadNames = [')) {
    const m = /^ThreadNames = \[([\s\S]*)\];$/.exec(text);
    required(m, 'Malformed thread names');
    const item = /\s*'((?:\\.|[^'\\])*)'\s*,\s*/gy;
    const names = [];
    while (item.lastIndex < m[1].length) {
      const part = item.exec(m[1]);
      required(part, 'Malformed thread name');
      names.push(part[1].replace(/\\(['"\\])/g, '$1'));
    }
    data.ThreadNames = names;
  } else if (!memoryOnly && text.startsWith('TimerInfo[')) {
    const m = /^TimerInfo\[(\d+)\] = MakeTimer\((\d+),\s*("(?:\\.|[^"\\])*"),/.exec(text);
    required(m && m[1] === m[2] && +m[2] <= 100000, 'Malformed timer information');
    data.TimerInfo.push({id: +m[2], name: JSON.parse(m[3])});
  } else if (!memoryOnly && /^S\.(?:tt|ts|ti)\d+ =/.test(text)) {
    const m = /^S\.(tt|ts|ti)(\d+) = \[\n([\s\S]*)\n\];$/.exec(text);
    required(m && +m[2] === data.Frames.length && !pending[m[1]], 'Malformed frame event table');
    pending[m[1]] = eventRows(m[3], +m[2], m[1], pending.tt);
  } else if (text.startsWith('Frames[')) {
    const m = /^Frames\[(\d+)\] = MakeFrame\(([^()]+)\);$/.exec(text);
    required(m && +m[1] === data.Frames.length && +m[1] < count, 'Missing frame records');
    const a = m[2].split(',').map(t => t.trim());
    required(a.length === 22 && ['ts','tt','ti','tl'].every((name,i) => a[5+i] === 'S.'+name+m[1]), 'Malformed frame record');
    const frame = {framestart: number(a[1]), frameend: number(a[2]), paused: number(a[9]),
      incomplete: number(a[10]), usedmemorymb: number(a[12]), freememorymb: number(a[13])};
    if (!memoryOnly) {
      const {tt, ti, ts} = pending;
      required(tt && tt.length === ti?.length && tt.length === ts?.length, 'Incomplete frame event table');
      frame.tt = []; frame.ti = []; frame.ts = [];
      for (let thread = 0; thread < tt.length; thread++) {
        const kinds = tt[thread], ids = ti[thread], times = ts[thread];
        required(kinds.length === ids.length && kinds.length === times.length, 'Incomplete frame events');
        const kindsOut = [], idsOut = [], timesOut = [];
        for (let i = 0; i < kinds.length; i++) {
          if (kinds[i] !== 0 && kinds[i] !== 1) continue;
          kindsOut.push(kinds[i]); idsOut.push(ids[i]); timesOut.push(times[i]);
        }
        frame.tt.push(kindsOut); frame.ti.push(idsOut); frame.ts.push(timesOut);
      }
    }
    data.Frames.push(frame);
    pending = {};
  }
}

async function main() {
  const chunks = [];
  let bytes = 0;
  for (;;) {
    const block = Buffer.allocUnsafe(64 * 1024);
    const n = fs.readSync(0, block, 0, block.length, null);
    if (n === 0) break;
    bytes += n;
    required(bytes <= limit, 'HTML exceeds capture size limit');
    chunks.push(block.subarray(0, n));
  }
  const html = Buffer.concat(chunks, bytes).toString('utf8');
  function comment(offset) {
    const i = html.indexOf('<!--', offset), j = html.indexOf('-->', i + 4);
    required(i >= 0 && j >= i + 4, 'Unsupported MicroProfiler HTML; provide exported viewer-data JSON');
    return {body: html.slice(i+4, j), end: j+3};
  }
  const raw = comment(0);
  required(raw.body.startsWith('R0FL'), 'Unsupported MicroProfiler HTML; expected R0FL frame dump');
  function inflate(text, bytes) {
    return zlib.inflateSync(Buffer.from(text, 'base64').subarray(8), {maxOutputLength: bytes});
  }
  const code = inflate(comment(raw.end).body, 32 * 1024 * 1024).toString('utf8');
  required(crypto.createHash('sha256').update(code).digest('hex') === decoderHash,
    'Unsupported MicroProfiler decoder revision; provide exported viewer-data JSON');
  const binary = Buffer.concat([Buffer.from('\0\0\0\0R0FL'), inflate(raw.body.slice(4), limit)]);
  const scope = vm.createContext({ TextDecoder, TextEncoder, WebAssembly, console: {log(){}, warn(){}, error(){}},
    atob: s => Buffer.from(s, 'base64').toString('binary'), ExecStatement: accept, SaveExportResult(){} });
  vm.runInContext('globalThis.self = globalThis; globalThis.window = globalThis;', scope);
  vm.runInContext(code, scope, {timeout: 10000});
  const tools = await scope.ToolsModule();
  scope.Tools = tools;
  tools.ccall('Init', 'number', [], []);
  const ptr = tools._malloc(binary.length);
  required(ptr, 'MicroProfiler decoder allocation failed');
  tools.HEAPU8.set(binary, ptr);
  tools.cwrap('ParseRaw', 'number', ['string','number','number'])('{"fileName":"capture.html","localId":0,"localGroupId":0}', ptr, binary.length);
  tools._free(ptr);
  required(count && data.Frames.length === count, 'Incomplete MicroProfiler capture');
  const result = JSON.stringify(data);
  required(Buffer.byteLength(result) <= limit, 'Decoded capture exceeds size limit');
  fs.writeFileSync(1, result);
}

main().catch(error => { console.error(error.message); process.exitCode = 1; });
