// Makes the file a new server starts with, the places on the map: node make-start.mjs <nextm_core.db>
import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

const to = process.argv[2];
if (!to) throw Error("usage: node make-start.mjs <nextm_core.db>");
const start = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, "places.json"), "utf8"));
fs.mkdirSync(path.dirname(path.resolve(to)), { recursive: true });
fs.rmSync(to, { force: true });
const db = new DatabaseSync(to);
for (const sql of start.schema) db.exec(sql);
for (const [table, rows] of [["nextm_meta", start.meta], ["nextm_places", start.places]])
  for (const row of rows) {
    const names = Object.keys(row);
    db.prepare(`insert into "${table}" (${names.map((n) => `"${n}"`).join(", ")}) values (${names.map(() => "?").join(", ")})`).run(...Object.values(row));
  }
db.close();
console.log("made", to);
