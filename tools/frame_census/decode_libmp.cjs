// Read the container as bytes with the hash-verified official LibMP offline API.
'use strict';
const fs = require('node:fs');
const LibMP = require('./LibMP.cjs');

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function memory(session, frames, first) {
  function byFrame(name, field) {
    const id = session.FindCounterId('/frame_stats/basic/' + name);
    if (!id) return;
    for (const sample of session.FetchCounterSamples(id)) {
      const frame = frames[sample.frameId - first];
      if (frame) {
        check(Number.isSafeInteger(sample.value) && sample.value >= 0, 'Invalid frame memory sample');
        frame[field] = sample.value;
      }
    }
  }
  byFrame('memory_used_bytes', 'used_memory_bytes');
  byFrame('memory_free_bytes', 'free_memory_bytes');
  const counters = [];
  const ids = session.FindCounterIds('/memory/**');
  check(ids.length <= 100000, 'Too many memory counters');
  const names = new Map([[0, '']]);
  function counterPath(id, depth) {
    if (names.has(id)) return names.get(id);
    check(depth < 128, 'Invalid counter ancestry');
    const desc = session.FetchCounterDesc(id);
    check(desc, 'Missing memory counter descriptor');
    const path = counterPath(desc.parent, depth + 1) + '/' + desc.counterName;
    check(path.length <= 2048, 'Memory counter path exceeds limit');
    names.set(id, path);
    return path;
  }
  for (const id of ids) {
    const name = counterPath(id, 0);
    if (!name.startsWith('/memory/')) continue;
    const last = session.FetchLastCounterSample(id);
    if (last) {
      check(Number.isSafeInteger(last.value) && last.value >= 0, 'Invalid memory counter');
      counters.push({ name, frame_id: last.frameId, value_bytes: last.value });
    }
  }
  return counters;
}

async function main() {
  const size = fs.fstatSync(0).size;
  check(size > 0 && size <= 128 * 1024 * 1024, 'Invalid LibMP capture size');
  const input = Buffer.allocUnsafe(size);
  let offset = 0;
  while (offset < size) {
    const n = fs.readSync(0, input, offset, size-offset, null);
    check(n > 0, 'Incomplete LibMP capture');
    offset += n;
  }
  const lib = await LibMP.create();
  const session = lib.Session.OpenFromBuffer(input);
  check(session?.IsValid(), 'Unsupported or damaged Roblox LibMP capture');
  try {
    const first = session.GetFrameIdMin(), last = session.GetFrameIdMax();
    check(first > 0 && last >= first && last-first < 100000, 'Invalid LibMP frame range');
    const global = session.FetchGlobalDesc();
    check(global.tickToMsCpu > 0 && global.tickToMsGpu >= 0, 'Invalid profiler clocks');
    const origin = session.FetchFrameDesc(first).tickStartCpu;
    const cpuTime = tick => Number(tick - origin) * global.tickToMsCpu;
    const threads = session.FetchThreadIds();
    check(threads.length <= 4096, 'Too many profiler threads');
    const indices = new Map(threads.map((id,i) => [id, i]));
    const threadInfo = threads.map(id => session.FetchThreadDesc(id));
    const placeIds = [...new Set(session.FetchPlaceIdSamples().map(sample => String(sample.value)))];
    const data = {
      LibMP: true, GeneralInfo: {PlaceId: placeIds.length === 1 ? placeIds[0] : null},
      ThreadGpu: threadInfo.map(t => t.isGpu), ThreadNames: threadInfo.map(t => t.threadName),
      ThreadClobbered: [], TimerInfo: [], Frames: [],
    };
    const frames = data.Frames;
    const memoryOnly = process.argv[2] === 'memory';
    let gpuOrigin;
    for (let id = first; id <= last; id++) {
      const desc = session.FetchFrameDesc(id);
      check(desc, 'Missing LibMP frame');
      const frame = {frame_id: id, absolute_frame_id: desc.frameAbsoluteId, framestart: cpuTime(desc.tickStartCpu), frameend: cpuTime(desc.tickEndCpu),
        paused: desc.isPaused, incomplete: desc.isIncomplete};
      if (gpuOrigin === undefined && desc.tickStartGpu > 0n) gpuOrigin = desc.tickStartGpu;
      if (!memoryOnly) {
        frame.tt = threads.map(() => []);
        frame.ts = threads.map(() => []);
        frame.ti = threads.map(() => []);
        check(!desc.threadLogs.some(log => log.isRemoved && log.logEntriesNum > 0), 'Removed thread log with recorded events');
      }
      frames.push(frame);
    }
    if (memoryOnly) {
      data.LibMPCounters = memory(session, frames, first);
    } else {
      const timers = session.FetchTimerIds();
      check(timers.length <= 100000, 'Too many timer definitions');
      data.TimerInfo = timers.map(id => ({id, name: session.FetchTimerDesc(id).timerName}));
      const iter = session.CreateLogIterator();
      try {
        // Exclude synthetic scope stitching. Timed events use their lane's original clock.
        iter.Configure({skipThreadStackResume: true, skipThreadStackDepthSync: true, skipTimestampNormalization: true});
        iter.RewindTo(first, last);
        const state = iter.GetState();
        let entries = 0;
        while (iter.Step()) {
          if (!(state.isEnter() || state.isExit()) || state.isFrameStitching()) continue;
          check(++entries <= 4000000, 'LibMP timed event limit exceeded');
          const frame = frames[state.frameId() - first];
          const t = indices.get(state.threadId());
          check(frame && t !== undefined, 'Invalid frame or thread reference');
          const tick = state.timestamp();
          let time = cpuTime(tick);
          if (data.ThreadGpu[t]) {
            check(global.tickToMsGpu > 0, 'Missing GPU clock scale');
            gpuOrigin ??= tick;
            time = Number(tick - gpuOrigin) * global.tickToMsGpu;
          }
          frame.tt[t].push(state.isEnter() ? 1 : 0);
          frame.ti[t].push(state.timerId());
          frame.ts[t].push(time);
        }
      } finally {
        iter.Dispose();
      }
    }
    const result = JSON.stringify(data);
    check(Buffer.byteLength(result) <= 128 * 1024 * 1024, 'Decoded capture exceeds size limit');
    fs.writeFileSync(1, result);
  } finally {
    session.Dispose();
  }
}

main().catch(error => { console.error(error.message); process.exitCode = 1; });
