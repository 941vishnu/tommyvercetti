const fs=require('fs'),path=require('path'),crypto=require('crypto');
const root=process.cwd(),out=path.join(root,'outputs/75fps-plan-gpt');
const roots=['work/CNF-Larp-home-gemini/logs','work/CNF-data-gpt/logs','work/Darner-home/logs','work/ReVIctory-measurements','C:/Users/user/AppData/Local/revictory/logs','outputs'];
const files=[];
for(const dir of roots){if(!fs.existsSync(dir))continue;for(const e of fs.readdirSync(dir,{withFileTypes:true}))if(e.isFile()&&/\.(log|txt)$/.test(e.name)&&(/play|larp|darner|launcher|smoke/.test(e.name)))files.push(path.resolve(dir,e.name));}
const quant=(a,q)=>a.length?[...a].sort((a,b)=>a-b)[Math.ceil((a.length-1)*q)]:null;
const results=[];
for(const file of [...new Set(files)]){
 const stat=fs.statSync(file);if(stat.size>150e6)continue;
 const raw=fs.readFileSync(file),txt=raw.toString('utf8').replace(/\x1b\[[0-9;]*m/g,''),lines=txt.split(/\r?\n/);
 const frames=[],hist=[],waits=[],refusals=[],vram=[],events=[],config=[],valveEvents=[],leftOut=[];
 let dropWindows=0,indirectWindows=0;
 lines.forEach((l,i)=>{
  const t=l.match(/^\d{4}-\d\d-\d\dT\S+/)?.[0];let m;
  if((m=l.match(/ ([\d.]+) fps, ([\d.]+) ms\/frame .*? (\d+) draws\/frame; dropped per frame: (\d+) without a host pipeline \((\d+) being made\), (\d+) indirect executions(?:; the card about ([\d.]+)% busy)?/))){frames.push({line:i+1,time:t,fps:+m[1],ms:+m[2],draws:+m[3],drops:+m[4],pending:+m[5],indirect:+m[6],busy:m[7]?+m[7]:null});if(+m[4])dropWindows++;if(+m[6])indirectWindows++;}
  if((m=l.match(/times between presents over (\d+) frames: shortest ([\d.]+) ms, median ([\d.]+), 95th percentile ([\d.]+), 99th ([\d.]+), longest ([\d.]+)/)))hist.push({line:i+1,time:t,n:+m[1],median:+m[3],p95:+m[4],p99:+m[5],max:+m[6]});
  if(/pipeline: a draw or dispatch waited/.test(l))waits.push({line:i+1,text:l,ms:+(l.match(/\bms=(\d+)/)?.[1]||0)});
  if(/streamed memory: \d+ refusals?/.test(l))refusals.push({line:i+1,text:l,count:+(l.match(/streamed memory: (\d+)/)?.[1]||0)});
  if((m=l.match(/card's own memory in use (\d+) of a budget of (\d+)/)))vram.push({line:i+1,used:+m[1],budget:+m[2],headroom:+m[2]-m[1]});
  if(/closed-loop headroom valve adjusted/.test(l)){valveEvents.push({line:i+1,text:l}); const h=l.match(/headroom_mb=(\d+) used_mb=(\d+) system_budget_mb=(\d+)/);if(h)vram.push({line:i+1,used:+h[2],budget:+h[3],headroom:+h[1],source:'valve event'});}
  if(/pipeline: left out|pipeline: not made, the driver's compiler crashed/.test(l))leftOut.push({line:i+1,text:l});
  if(/provenance|3-zone L3|thread placement:|host device: selected|settings       |the title's output size|FSR: FidelityFX|recording threads:|pipelines left out|wave lanes/.test(l))config.push({line:i+1,text:l});
  if(/ERROR|device (?:removed|lost)|DXGI_ERROR|access violation|mip.*(?:engag|recover)|valve.*(?:engag|recover)/i.test(l))events.push({line:i+1,text:l.slice(0,900)});
 });
 const high=frames.filter(f=>f.draws>=1000),heavy=frames.filter(f=>f.draws>=4000);
 const summarize=a=>({windows:a.length,p10_fps:quant(a.map(x=>x.fps),.1),median_fps:quant(a.map(x=>x.fps),.5),p90_fps:quant(a.map(x=>x.fps),.9),min_fps:quant(a.map(x=>x.fps),0),median_busy:quant(a.filter(x=>x.busy!==null).map(x=>x.busy),.5)});
 const result={file:path.relative(root,file),bytes:stat.size,sha256:crypto.createHash('sha256').update(raw).digest('hex'),firstTimestamp:txt.match(/\d{4}-\d\d-\d\dT[^ ]+/)?.[0],lastTimestamp:[...txt.matchAll(/\d{4}-\d\d-\d\dT[^ ]+/g)].at(-1)?.[0],all:summarize(frames),draws_ge_1000:summarize(high),draws_ge_4000:summarize(heavy),histogramWindows:hist.length,maxWindowP99:quant(hist.map(x=>x.p99),1),maxPresentMs:quant(hist.map(x=>x.max),1),dropWindows,indirectWindows,waitCount:waits.length,topWaits:waits.sort((a,b)=>b.ms-a.ms).slice(0,8),refusalWindows:refusals.length,maxRefusalWindow:refusals.sort((a,b)=>b.count-a.count)[0],vramUsedMin:quant(vram.map(x=>x.used),0),vramUsedMax:quant(vram.map(x=>x.used),1),minLiveHeadroom:quant(vram.map(x=>x.headroom),0),valveEvents,leftOut,errorEventCount:events.length,events:events.slice(0,12),config};
 results.push(result);
 if(file.includes('20261208-111158'))fs.writeFileSync(path.join(out,'latest-windows-gpt.json'),JSON.stringify({frames,hist,vram,waits,refusals,events},null,2));
}
fs.writeFileSync(path.join(out,'session-inventory-gpt.json'),JSON.stringify(results,null,2));
const summary=results.map(r=>({file:r.file,bytes:r.bytes,start:r.firstTimestamp,windows:r.all.windows,draws_ge_1000:r.draws_ge_1000,draws_ge_4000:r.draws_ge_4000,maxPresentMs:r.maxPresentMs,topWaitMs:r.topWaits[0]?.ms,refusals:r.maxRefusalWindow?.count,minLiveHeadroom:r.minLiveHeadroom,dropWindows:r.dropWindows,errors:r.errorEventCount}));
fs.writeFileSync(path.join(out,'session-summary-gpt.json'),JSON.stringify(summary,null,2));
console.log(JSON.stringify({files:results.length,bytes:results.reduce((s,r)=>s+r.bytes,0),latest:summary.filter(r=>r.file.includes('20261208-111158')),recent:summary.filter(r=>r.windows>30&&r.file.includes('home-gemini')).slice(-10)},null,2));
