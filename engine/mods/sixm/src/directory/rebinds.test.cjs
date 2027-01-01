'use strict';
const {test}=require('node:test'), assert=require('node:assert/strict');
const fs=require('node:fs'), vm=require('node:vm'), path=require('node:path');
// Enough of a page for rebinds.js: elements keep their children, and are found by id.
function settings(){
  const made=[], heard={}, sent=[];
  const make=id=>{const e={id,dataset:{},style:{},children:[],hidden:false,value:'',textContent:'',
    classList:{toggle(){},add(){},remove(){}},append(...c){e.children.push(...c);},replaceChildren(...c){e.children=c;},
    setAttribute(){},getAttribute(){return null;},addEventListener(){},focus(){},scrollIntoView(){},closest(){return null;},
    contains(){return false;},matches(){return false;},querySelectorAll(){return [];}};made.push(e);return e;};
  const hint=make('');
  const document={activeElement:null,createElement:()=>make(''),querySelector:()=>null,querySelectorAll:sel=>sel==='[data-talk-key]'?[hint]:[],
    getElementById:id=>made.findLast(e=>e.id===id)||make(id)};
  const window={addEventListener:(type,f)=>{(heard[type]||=[]).push(f);}};
  const fetch=async(route,{body})=>{sent.push([route,JSON.parse(body)]);return {json:async()=>({ok:true})};};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'rebinds.js'),'utf8'),{window,document,fetch,setTimeout,clearTimeout,queueMicrotask,Event});
  return {window,sent,hint,$:document.getElementById,key:e=>heard.keydown.forEach(f=>f({preventDefault(){},stopImmediatePropagation(){},...e}))};
}
const model=row=>({rows:[{id:'roster',label:'Player list',group:'Shortcuts',key:74,pad:0,wheel:'None',defaultKey:0xC0,defaultPad:0,...row}],
  keys:[[0,'Unbound'],[74,'J'],[0xC0,'Backtick'],[0xDC,'Backslash'],[0xDE,'Apostrophe']],pads:[[0,'Unbound'],[0x200,'RB']],holdKeys:{}});
test('Reset defaults takes the wheel inputs off the list, as off the game',async()=>{
  const s=settings();
  s.window.SixMRebinds.show(model({wheel:'Button 5'}));
  assert.equal(s.$('wheel-roster').textContent,'Button 5');
  await s.$('bindReset').onclick();
  assert.equal(s.$('key-roster').textContent,'Backtick');
  assert.equal(s.$('wheel-roster').textContent,'None');
});
test('hints name the talk key wherever it is: keyboard, controller or wheel',()=>{
  for(const [row,shown] of [
    [{key:74,pad:0x200,wheel:'Button 5'},'J'],
    [{key:0,pad:0x200,wheel:'Button 5'},'RB'],
    [{key:0,pad:0,wheel:'Button 5'},'Button 5'],
    [{key:0,pad:0,wheel:'None'},'Unbound'],
  ]){
    const s=settings();
    s.window.SixMRebinds.show(model({id:'talk',...row}));
    assert.equal(s.hint.textContent,shown);
  }
});
test('the key under Esc is Backtick on any layout, and no other key is',()=>{
  const under=(keyCode,key)=>({code:'Backquote',keyCode,key});
  for(const [layout,pressed,bound] of [
    ['US `',under(0xC0,'`'),[0xC0]],
    ['UK `',under(0xDF,'`'),[0xC0]],
    ['UK \'@',{code:'Quote',keyCode:0xC0,key:"'"},[]],
    ['German ^',under(0xDC,'Dead'),[0xC0]],
    ['German ö',{code:'Semicolon',keyCode:0xC0,key:'ö'},[]],
    ['French ²',under(0xDE,'²'),[0xC0]],
    ['French ù',{code:'Quote',keyCode:0xC0,key:'ù'},[]],
    ['US \\',{code:'Backslash',keyCode:0xDC,key:'\\'},[0xDC]],
  ]){
    const s=settings();
    s.window.SixMRebinds.show(model());
    s.$('key-roster').onclick();
    s.key(pressed);
    assert.deepEqual(s.sent.map(([,row])=>row.value),bound,layout);
  }
});
