// Usage: node tests/bench.mjs /absolute/guest/project [SSH options] user@host
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';

const [dir, ...args] = process.argv.slice(2);
assert(/^\/[a-zA-Z0-9_./-]+$/.test(dir) && args.length);
const children = [];
function launch(script) {
    const p = spawn('ssh', ['-T','-o','StrictHostKeyChecking=yes','-o','BatchMode=yes',
        '-o','ControlPath=none',...args,'cd '+dir+' && python3 tests/'+script],
        {stdio:['pipe','pipe','inherit'], windowsHide:true});
    children.push(p);
    return p;
}
const cleanup = () => children.forEach(p => p.kill());
const timer = setTimeout(() => {cleanup(); process.exit(1);}, 180000);
try {
    const control = launch('bench.py');
    const lines = createInterface({input:control.stdout})[Symbol.asyncIterator]();
    const next = async () => JSON.parse((await lines.next()).value);
    const ready = () => control.stdin.write('ready\n');
    const {path,n,warm,hz} = await next();
    assert(/^\/tmp\/[\w.-]+\/bench\/display\.sock$/.test(path));
    const remote = launch('live_display.py '+path);
    const stream = remote.stdout[Symbol.asyncIterator]();
    async function exchange(data, size) {
        remote.stdin.write(data);
        let buf = Buffer.alloc(0);
        while (buf.length < size) {
            const chunk = await stream.next();
            assert(!chunk.done, 'SSH EOF');
            buf = Buffer.concat([buf,chunk.value]);
        }
        assert.equal(buf.length,size);
        return buf;
    }
    function header(buf,op,seq,len=28) {
        assert.equal(buf.readUInt32BE(),0x58313201);
        assert.equal(buf.readUInt32BE(4),len);
        assert.equal(buf.readUInt32BE(8),0x01000000+op);
        assert.equal(buf.readBigUInt64BE(12),BigInt(seq));
    }
    async function call(seq,op,fields,len) {
        const data = Buffer.alloc(28+fields.length*4);
        data.writeUInt32BE(0x58313201);
        data.writeUInt32BE(data.length,4);
        data.writeUInt16BE(op,10);
        data.writeBigUInt64BE(BigInt(seq),12);
        fields.forEach((v,i)=>data.writeUInt32BE(v,28+i*4));
        const buf = await exchange(data,len);
        header(buf,op,seq,len);
        return buf;
    }
    const setup = await call(1,0,[0,2,8,0],60);
    assert.equal(setup.readUInt32BE(56),8);
    await call(2,2,[1,128,64],28);
    await call(3,7,[1,0,0,128,64],28);
    ready();
    const results = [];
    for (;;) {
        const spec = await next();
        if (spec.done) {
            const pixel = await call(spec.done,4,[1,127,63],32);
            assert.equal(pixel.readUInt32BE(28),0x114477);
            ready();
            assert((await lines.next()).done);
            break;
        }
        const {name, batch, ops} = spec;
        const templates = spec.templates.map(s=>Buffer.from(s,'base64'));
        const bytes = templates.reduce((acc,t)=>acc+t.length+28,0);
        function report(transport,samples,ticks) {
            assert.equal(samples.length,n);
            const sorted = [...samples].sort((a,b)=>a-b);
            const ms = q => +(sorted[Math.ceil(n*q)-1]/1e6).toFixed(3);
            const seconds = samples.reduce((a,b)=>a+b,0)/1e9;
            const row = {name,transport,batch,requests:ops.length,waits:batch?1:ops.length,
                bytes,p50_ms:ms(.5),p99_ms:ms(.99),cpu_ms:1000*ticks/hz,
                wire_MiB_s:+(n*bytes/1048576/seconds).toFixed(3)};
            results.push(row);
            console.error(JSON.stringify(row));
        }
        const local = await next();
        report('unix',local.local,local.ticks);
        const samples = [];
        let seq = spec.seq;
        for (let i=0;i<n+warm;i++) {
            if (i===warm) {ready(); assert((await next()).go);}
            const packets = templates.map((t,j)=>{
                const buf=Buffer.from(t);
                buf.writeBigUInt64BE(BigInt(seq+j),12);
                return buf;
            });
            const groups = batch ? [Buffer.concat(packets)] : packets;
            const size = batch ? 28*ops.length : 28;
            const replies=[];
            const start=process.hrtime.bigint();
            for (const group of groups) replies.push(await exchange(group,size));
            const elapsed=Number(process.hrtime.bigint()-start);
            const data=Buffer.concat(replies);
            ops.forEach((op,j)=>header(data.subarray(j*28),op,seq+j));
            seq+=ops.length;
            if (i>=warm) samples.push(elapsed);
        }
        ready();
        report('ssh',samples,(await next()).ticks);
    }
    console.log(JSON.stringify({n,warm,hz,results},null,2));
    if (process.env.X12_CHECK_BUDGET === '1') {
        for (const transport of ['unix','ssh']) {
            const draw = results.filter(r=>r.name==='draw' && r.transport===transport);
            const single = draw.find(r=>!r.batch);
            const batch = draw.find(r=>r.batch);
            assert.equal(single.bytes,batch.bytes);
            assert.equal(batch.waits,1);
            assert(batch.p50_ms <= single.p50_ms / 2, transport+' median budget');
            assert(batch.p99_ms <= single.p99_ms, transport+' p99 budget');
        }
    }
} finally {
    clearTimeout(timer);
    cleanup();
}
