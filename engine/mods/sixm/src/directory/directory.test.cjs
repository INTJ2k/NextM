'use strict';
const {test}=require('node:test'), assert=require('node:assert/strict');
const fs=require('node:fs'), vm=require('node:vm'), path=require('node:path');
// Enough of a page for directory.js: its elements take whatever they are told, keep their
// children and the focus, and one has a label.
function page(){
  const make=(tag='div')=>{const e={tagName:tag.toUpperCase(),dataset:{},style:{},children:[],childNodes:[],firstChild:{nodeValue:''},hidden:false,value:'',textContent:'',
    classList:{toggle(){},add(){},remove(){}},append(...c){e.children.push(...c);},replaceChildren(...c){e.children=c;},remove(){},
    focus(){document.activeElement=e;},click(){e.onclick?.();},scrollIntoView(){},contains(){return false;},
    setAttribute(){},getAttribute(){return null;},removeAttribute(){},addEventListener(){},closest(){return null;},
    querySelector(){return make();},querySelectorAll(){return [];}};return e;};
  const ids=new Map(), tab=make(), heard={message:[],keydown:[]}, sent=[];
  tab.dataset.t='servers';tab.textContent='Servers';
  const document={activeElement:null,documentElement:make(),body:make(),createElement:make,createElementNS:make,createTextNode:make,
    getElementById:id=>ids.get(id)||(ids.set(id,make()),ids.get(id)),
    querySelector:()=>make(),querySelectorAll:sel=>sel==='[data-t]'?[tab]:[]};
  const screens=[...fs.readFileSync(path.join(__dirname,'index.html'),'utf8').matchAll(/data-menu-screen="([^"]+)"/g)]
    .map(([,menuScreen])=>Object.assign(make(),{dataset:{menuScreen}}));
  document.getElementById('app').querySelectorAll=sel=>sel==='[data-menu-screen]'?screens:[];
  const window={document,addEventListener:(type,f)=>heard[type]?.push(f)};
  const fetch=async(route,{body})=>{sent.push([route,JSON.parse(body)]);return {ok:true,json:async()=>({ok:true})};};
  const context=vm.createContext({window,document,setTimeout,clearTimeout,matchMedia:()=>({matches:false}),fetch});
  const run=file=>vm.runInContext(fs.readFileSync(path.join(__dirname,file),'utf8'),context);
  run('menu-kit.js');context.SixMMenu=window.SixMMenu;run('directory.js');
  // A key as a browser has it: what the page leaves alone presses the button with the focus.
  const key=name=>{
    const target=document.activeElement||document.body;let left=true;
    heard.keydown.forEach(f=>f({key:name,target,preventDefault(){left=false;}}));
    if(left&&name==='Enter'&&target.tagName==='BUTTON')target.click();
  };
  return {tab,sent,key,$:document.getElementById,rows:()=>document.getElementById('list').children,
    click:e=>{e.focus();e.click();},send:data=>heard.message.forEach(f=>f({data}))};
}
const model=(type,text)=>({type,text,history:[],news:[],switches:{},servers:[]});
const servers=['One','Two','Three'].map((name,i)=>({id:String(i).repeat(24),name,description:'',tags:[],mode:'free',players:0,capacity:32,compatible:true}));
test('Ping options explain the choice before sending a saved preference, never a join',()=>{
  for(const on of [false,true]){
    const p=page();
    p.send({...model('sixm-directory',{}),servers,pings:on});
    assert.equal(p.$('pingState').textContent,on?'On':'Off');
    assert.equal(p.$('pingPanel').hidden,true);
    p.click(p.$('pingControl'));
    assert.equal(p.$('pingPanel').hidden,false);
    p.click(p.$('pingCancel'));
    assert.equal(p.$('pingPanel').hidden,true);
    assert.deepEqual(p.sent,[]);
    p.click(p.$('pingControl'));
    p.click(p.$('pingToggle'));
    assert.deepEqual(p.sent,[['/server-pings',{on:!on}]]);
  }
});
test('Ping is per row, updates the selection and never turns a missing result into zero',()=>{
  const p=page();
  const show=(pings,samples)=>p.send({...model('sixm-directory',{}),pings,
    servers:servers.map((s,i)=>({...s,...samples[i]}))});
  const labels=()=>p.rows().map(row=>row.children.find(c=>c.className?.startsWith('ping ')));
  show(false,[{ping:12}]);
  assert.equal(p.$('serverPing').textContent,'—');
  show(true,[{checking:true},{ping:null},{ping:0}]);
  assert.deepEqual(labels().map(e=>e.textContent),['…','—','—']);
  p.click(p.rows()[1]);
  show(true,[{ping:31},{ping:85},{ping:180}]);
  assert.deepEqual(labels().map(e=>e.textContent),['31 ms','85 ms','180 ms']);
  assert.deepEqual(labels().map(e=>e.className),['ping good','ping fair','ping poor']);
  assert.equal(p.$('serverPing').textContent,'85 ms');
  assert.deepEqual(p.sent,[]);
});
test('Access notes follow selection and cannot grant Fluxer consent',()=>{
  const p=page();
  const show=flags=>p.send({...model('sixm-directory',{}),servers:[{...servers[0],...flags}]});
  show({access:'Host note: Fluxer sign-in',denied:true});
  assert.match(p.$('accessHint').textContent,/Recently denied.*Fluxer sign-in/);
  assert.equal(p.$('fluxerHint').hidden,true);
  p.click(p.$('join'));
  assert.deepEqual(p.sent,[['/join',{id:servers[0].id}]]);
  show({});
  assert.equal(p.$('accessHint').textContent,'Access requirements not listed.');
});
test('A stale or unanswered listing warns without changing the selected destination',()=>{
  for(const [flags,hint] of [[{late:true},/Last server update/],[{silent:true,late:true},/No recent response/]]){
    const p=page();
    p.send({...model('sixm-directory',{}),servers:[{...servers[0],...flags}]});
    assert.match(p.$('serverKicker').textContent,hint);
    p.click(p.$('join'));
    assert.deepEqual(p.sent,[['/join',{id:servers[0].id}]]);
  }
});
test('Quick Play is a separate action without an address, server id or Fluxer consent',()=>{
  for (const [quick,joining] of [[false,false],[true,true],[true,false]]) {
    const p=page();
    p.send({...model('sixm-directory',{}),servers,quick,joining});
    p.click(p.$('quickPlay'));
    assert.deepEqual(p.sent,quick&&!joining?[['/quick',{}]]:[]);
  }
});
test('Quick Play shows its network notice before starting and can cancel a pending search',()=>{
  const p=page();
  p.send({...model('sixm-directory',{}),servers,quick:true});
  assert.equal(p.$('quickHint').hidden,false);
  p.send({...model('sixm-directory',{}),servers,quick:true,searching:true,joining:true});
  assert.equal(p.$('join').disabled,true);
  assert.equal(p.$('quickPlay').hidden,false);
  assert.match(p.$('status').textContent,/reachable/);
  p.click(p.$('quickPlay'));
  assert.deepEqual(p.sent,[['/cancel-quick',{}]]);
});
test('Enter joins the server that is highlighted, whatever has the focus',()=>{
  for(const [how,choose,name] of [
    ['nothing clicked',()=>{},'Three'],
    ['a row clicked',p=>p.click(p.rows()[1]),'Two'],
    ['a row clicked, then up',p=>{p.click(p.rows()[1]);p.key('ArrowUp');},'One'],
    ['another button, then down',p=>{p.$('refresh').focus();p.key('ArrowDown');},'One'],
    ['the Continue card clicked',p=>{p.click(p.rows()[0]);p.click(p.$('recent').children[0]);},'Three'],
  ]){
    const p=page();
    p.send({...model('sixm-directory',{}),servers,history:[{index:0,id:servers[2].id,name:'Three',at:0}]});
    p.$('refresh').tagName='BUTTON';
    choose(p);p.key('Enter');
    assert.deepEqual(p.sent,[['/join',{id:servers.find(s=>s.name===name).id}]],how);
  }
});
test('Enter on a button that is not the highlighted server presses that button',()=>{
  const p=page();
  p.send({...model('sixm-directory',{}),servers});
  p.rows()[2].focus();p.key('Enter');
  assert.deepEqual(p.sent,[],'a row reached with Tab is chosen first');
  p.key('Enter');
  assert.deepEqual(p.sent,[['/join',{id:servers[2].id}]]);
  const q=page();
  q.send({...model('sixm-directory',{}),servers});
  q.$('refresh').tagName='BUTTON';q.$('refresh').focus();q.key('Enter');
  assert.deepEqual(q.sent,[['/refresh',{}]]);
});
const ways={
  whole:(p,text)=>p.send(model('sixm-directory',text)),
  'in parts':(p,text)=>{p.send(model('sixm-directory-start',text));p.send({type:'sixm-directory-part',servers:[],done:true});},
};
for(const [how,send] of Object.entries(ways))test('a list sent '+how+' shows the labels in the player\'s language',()=>{
  const p=page();
  send(p,{servers:'Serveurs'});
  assert.equal(p.tab.textContent,'Serveurs');
  send(p,{servers:'Servers'});
  assert.equal(p.tab.textContent,'Servers','the language was changed since');
});

test('Sort by response or population without changing the selected server or joining',()=>{
  const p=page(),m={...model('sixm-directory',{}),pings:true,servers:[
    {...servers[0],ping:15,players:10,access:'Allowlist',build:'Build 210',buildSwitch:true},
    {...servers[1],players:27,noReply:true},
    {...servers[2],ping:58,players:8,recommended:true,build:'Build 211+'}
  ]};
  p.send(m);
  const order=()=>p.rows().map(r=>r.dataset.server[0]).join('');
  assert.equal(order(),'201');
  assert.match(p.$('connectionHint').textContent,/Recommended.*Responded.*211/);
  p.click(p.$('sortServers'));
  assert.equal(order(),'021');
  assert.equal(p.$('serverName').textContent,'Three');
  p.click(p.rows()[0]);
  assert.match(p.$('connectionHint').textContent,/Build 210.*switch likely/);
  p.click(p.$('sortServers'));
  assert.equal(order(),'102');
  p.click(p.rows()[0]);
  assert.match(p.$('connectionHint').textContent,/No ping reply.*Build not listed/);
  p.send({...m,pings:false});
  p.click(p.$('sortServers'));
  p.click(p.$('sortServers'));
  assert.equal(p.$('pingPanel').hidden,false);
  assert.deepEqual(p.sent,[]);
});
test('A pending manual join shows only reported stages, retry and file progress, and cancels by attempt',()=>{
  const p=page(),a={attempt:9,stage:'contact',name:'Harbour'};
  const show=(stage,extra={})=>p.send({...model('sixm-directory',{}),servers,joining:true,attempt:{...a,stage},...extra});
  show('contact');
  assert.equal(p.$('app').dataset.menuRoute,'joining');
  assert.equal(p.$('joinTarget').textContent,'Harbour');
  assert.equal(p.$('stageContact').className,'current');
  assert.equal(p.$('joinStep').textContent,'Step 1 of 3');
  show('contact',{attempt:{...a,stage:'contact',introduced:true,quick:true,pick:2}});
  assert.equal(p.$('joinKind').textContent,'Quick Play · Match 2');
  assert.match(p.$('joinDetail').textContent,/invite service/);
  show('contact',{attempt:{...a,retry:true}});
  assert.match(p.$('joinDetail').textContent,/again/);
  show('verify');
  assert.equal(p.$('stageContact').className,'done');
  assert.equal(p.$('stageVerify').className,'current');
  show('admission',{progress:'12 of 23 files'});
  assert.equal(p.$('joinDetail').textContent,'12 of 23 files');
  show('admission');
  assert.equal(p.$('stageAdmission').className,'current');
  assert.equal(p.$('joinStep').textContent,'Step 3 of 3');
  p.key('ArrowDown');p.key('Escape');
  assert.deepEqual(p.sent,[['/cancel-join',{attempt:9}]]);
  p.send({...model('sixm-directory',{}),servers,note:'Join cancelled.'});
  assert.equal(p.$('app').dataset.menuRoute,'directory');
  assert.equal(p.$('status').textContent,'Join cancelled.');
  p.click(p.$('cancelJoin'));
  assert.equal(p.sent.length,1);
});
test('File consent and signed switches take priority over cancellation',()=>{
  const p=page(),m={...model('sixm-directory',{}),servers,joining:true};
  p.send({...m,attempt:{attempt:2,stage:'verify',name:'Test'},files:{code:'123',required:true,files:2,size:'3 MB'}});
  assert.equal(p.$('app').dataset.menuRoute,'files');
  p.click(p.$('cancelJoin'));
  p.send({...m,changing:210,note:'Changing builds'});
  assert.equal(p.$('app').dataset.menuRoute,'joining');
  assert.equal(p.$('cancelJoin').hidden,true);
  assert.equal(p.$('joinDetail').textContent,'Changing builds');
  assert.equal(p.$('joinStep').hidden,true);
  p.click(p.$('cancelJoin'));
  assert.deepEqual(p.sent,[]);
});

test('Admission failure returns to the directory and explains the next step as plain text',()=>{
  const p=page(),m={...model('sixm-directory',{}),servers};
  p.send({...m,joining:true,attempt:{attempt:7,stage:'admission',name:'Harbour'}});
  p.send({...m,warning:true,note:'Server approval timed out. Retry or ask the host.'});
  assert.equal(p.$('app').dataset.menuRoute,'directory');
  assert.equal(p.$('directoryWarning').hidden,false);
  assert.match(p.$('directoryWarning').textContent,/Retry or ask the host/);
  p.send({...m,warning:false,note:'Ready'});
  assert.equal(p.$('directoryWarning').hidden,true);
  assert.deepEqual(p.sent,[]);
});
test('F8 and the bundled console share the same FasterMP colours and readable action text',()=>{
  const palette=file=>Object.fromEntries([...fs.readFileSync(path.join(__dirname,file),'utf8')
    .matchAll(/--([\w-]+):([^;}]+)/g)].map(([,name,value])=>[name,value]));
  const f8=palette('night.css'),consoleUI=palette('../console_ui/console.css');
  for(const key of ['base','panel','panel2','ink','soft','dim','mute','line','line2','pink','button','button-hover','cyan','on-cyan','amber','red']){
    assert.ok(f8[key],key);
    assert.equal(f8[key],consoleUI[key],key);
  }
  const luminance=hex=>hex.slice(1).match(/../g).reduce((sum,pair,i)=>{
    const v=parseInt(pair,16)/255;
    return sum+[.2126,.7152,.0722][i]*(v<=.04045?v/12.92:((v+.055)/1.055)**2.4);
  },0);
  for(const action of ['button','button-hover']){
    const stops=f8[action].match(/#[a-f\d]{6}/gi);
    for(const stop of stops)assert.ok(1.05/(luminance(stop)+.05)>=4.5,stop);
  }
  assert.ok((luminance(f8.cyan)+.05)/(luminance(f8['on-cyan'])+.05)>=4.5);
});
test('Listed requirements stay visually distinct from denials and network warnings',()=>{
  const p=page();
  p.send({...model('sixm-directory',{}),pings:true,servers:[
    {...servers[0],access:'Allowlist'},{...servers[1],access:'Allowlist',denied:true},{...servers[2],noReply:true}
  ]});
  const labels=p.rows().map(row=>row.children[1].children[0]);
  assert.equal(labels.find(l=>l.textContent==='Allowlist').className,'access-label requirement');
  for(const warning of ['Recently denied','No ping reply']){
    assert.equal(labels.find(l=>l.textContent===warning).className,'access-label');
  }
});
