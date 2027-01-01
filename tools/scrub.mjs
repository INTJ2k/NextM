// From NextM, after FasterMP's tools/scrub_build_paths.py. GPL-3.0-or-later: see LICENSE.
// Takes the home folder out of the
// diagnostic texts (.rdata) of a build. Nothing moves, and code stays byte for byte the same.
// usage: node scrub.mjs <file.dll|exe> ...
import fs from 'node:fs'
import os from 'node:os'
import crypto from 'node:crypto'
const home = os.homedir()
for (const file of process.argv.slice(2)) {
  const data = fs.readFileSync(file), before = Buffer.from(data)
  const pe = data.readUInt32LE(0x3c)
  if (data.toString('latin1', 0, 2) !== 'MZ' || data.toString('latin1', pe, pe + 4) !== 'PE\0\0') throw new Error('not a program: ' + file)
  const n = data.readUInt16LE(pe + 6), opt = data.readUInt16LE(pe + 20)
  const sections = Array.from({ length: n }, (_, i) => {
    const at = pe + 24 + opt + i * 40, start = data.readUInt32LE(at + 20)
    return { name: data.toString('latin1', at, at + 8).replace(/\0+$/, ''), start, end: start + data.readUInt32LE(at + 16), code: (data.readUInt32LE(at + 36) & 0x20000000) !== 0 }
  })
  const needles = [...new Set([home, home.replaceAll('\\', '/'), home.replaceAll('\\', '\\\\')])]
    .flatMap(v => ['latin1', 'utf16le'].map(enc => [Buffer.from(v, enc), Buffer.from('~' + '_'.repeat(v.length - 1), enc), v.toLowerCase(), enc]))
    .sort((a, b) => b[0].length - a[0].length)
  const find = (needle, from) => {
    // any letter case: latin1 keeps one character for each byte
    return lower.indexOf(needle.toString('latin1').toLowerCase(), from)
  }
  let lower = data.toString('latin1').toLowerCase(), count = 0
  for (const [needle, put] of needles) {
    for (let at = find(needle, 0); at >= 0; at = find(needle, at + needle.length)) {
      const s = sections.find(s => s.start <= at && at + needle.length <= s.end)
      if (!s || s.name !== '.rdata' || s.code) throw new Error(`${file}: the home folder is outside the diagnostic texts (${s?.name})`)
      put.copy(data, at); count++
    }
    lower = data.toString('latin1').toLowerCase()
  }
  for (const s of sections) if (s.code && !data.subarray(s.start, s.end).equals(before.subarray(s.start, s.end))) throw new Error('code changed')
  for (const [needle] of needles) if (find(needle, 0) >= 0) throw new Error('still there')
  fs.writeFileSync(file, data)
  console.log(file.split(/[\\/]/).at(-1), 'cleaned', count, 'paths; size the same:', data.length === before.length, crypto.createHash('sha256').update(data).digest('hex').slice(0, 16))
}
