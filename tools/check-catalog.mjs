import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import assert from 'node:assert/strict';

const path = 'manager/assets/applications.json';
const raw = readFileSync(path, 'utf8');
const data = JSON.parse(raw);
assert(Buffer.byteLength(raw) <= 256 * 1024);
assert.equal(data.schema_version, 1);
assert(Number.isSafeInteger(data.revision) && data.revision > 0);
const base = process.env.BASE_SHA;
if (base && !/^0+$/.test(base)) {
    assert(/^[a-f0-9]{40}$/.test(base));
    const previous = execFileSync('git', ['show', base + ':' + path], {encoding: 'utf8'});
    if (JSON.stringify(data) !== JSON.stringify(JSON.parse(previous))) {
        assert(data.revision > JSON.parse(previous).revision, 'Increase catalog revision');
    }
}
const string = s => typeof s === 'string' && Buffer.byteLength(s) <= 240 && !/\p{Cc}/u.test(s);
const part = s => string(s) && s.length > 0 && !/[\\/:*?"<>|]|[. ]$/.test(s);
const dir = s => string(s) && (!s || s.split(/[\\/]/).every(part));
const array = a => Array.isArray(a) && a.length <= 128;
const list = (a, test) => array(a) && a.every(test);
const ids = new Set();
assert(array(data.applications) && data.applications.length);
for (const app of data.applications) {
    assert(string(app.id) && app.id && !ids.has(app.id), 'Invalid or duplicate ID: ' + app.id);
    ids.add(app.id);
    assert(string(app.name) && app.name);
    assert(['local','manual','xrite','fiery','efi-verifier'].includes(app.kind)
        || (app.id === 'Onyx' && app.kind === 'onyx')
        || (app.id === 'ProfileMaker' && app.kind === 'profilemaker'));
    assert(!('multiple_installations' in app) || typeof app.multiple_installations === 'boolean');
    assert(list(app.executables, s => string(s) && /^[^\\/:*?"<>|\[\]]+\*?\.exe$/.test(s)) && app.executables.length, app.id);
    assert(list(app.products, s => string(s) && s.length));
    assert(list(app.parents, part));
    assert(list(app.sdk_dirs, dir) && (app.kind !== 'local' || app.sdk_dirs.length));
    assert(!('default_paths' in app) || list(app.default_paths, d =>
        ['program-files','system-drive'].includes(d.root) && dir(d.path) && /\.exe$/i.test(d.path)), app.id);
}
assert(list(data.scan_directories, dir) && data.scan_directories.length);
assert(array(data.scan_roots));
for (const r of data.scan_roots) {
    assert(['program-files','fixed-drive','app-data'].includes(r.root));
    assert(dir(r.directory) && list(r.prefixes, part) && (r.directory || r.prefixes.length));
    assert(!('applications' in r) || list(r.applications, id => ids.has(id)));
}
console.log('Validated catalog revision', data.revision, 'with', ids.size, 'applications');
