'use strict';
const $=id=>document.getElementById(id), frame=$('chat'), log=$('history'), form=$('compose'), line=$('line');
// The Night palette, states in their own colours. Names keep their blue, apart
// from what they say, so a busy chat stays easy to read.
const tones={dim:'#abb0ba',warn:'#f5c451',text:'#d6d9de',accent:'#93c5fd',good:'#ff3d8b',value:'#f6f7f3'};
let state=null,recall=null,draft='',pending=false,epoch=0;
// The words the game sends in the player's language (`text`); the page's own
// English for any it doesn't. data-t is an element's text, data-t-label its
// aria-label, data-t-placeholder its placeholder.
let words={};
const tr=(key,english,vars)=>(typeof words[key]==='string'?words[key]:english).replace(/\{(\w+)\}/g,(m,n)=>vars&&n in vars?String(vars[n]):m);
function translate(text){
  if(!text||typeof text!=='object'||JSON.stringify(text)===JSON.stringify(words))return;
  words=text;
  for(const [attr,key] of [[null,'t'],['aria-label','tLabel'],['placeholder','tPlaceholder']]){
    const sel='[data-'+key.replace(/[A-Z]/g,c=>'-'+c.toLowerCase())+']';
    for(const el of document.querySelectorAll?.(sel)||[]){
      const keep='en'+key[0].toUpperCase()+key.slice(1);
      if(el.dataset[keep]===undefined)el.dataset[keep]=attr?(el.getAttribute(attr)??''):el.textContent;
      const said=tr(el.dataset[key],el.dataset[keep]);
      if(attr)el.setAttribute(attr,said);else el.textContent=said;
    }
  }
}
const toBottom=()=>{log.scrollTop=log.scrollHeight;};
let lastEdit=null;
// Tab: what was typed before the first Tab, and how many since. The chat's
// script completes (commands, players, /help's), so the page only asks: the
// commands the page was sent can be cut short, the script knows them all.
let tabBase=null,tabStep=0,tabRequest=0;
function resetTab(){tabBase=null;tabStep=0;tabRequest++;}
async function complete(){
  if(!state?.open||pending||composing)return;
  // On a command's name the first Tab starts at the one marked in the list.
  if(tabBase===null){tabBase=line.value;tabStep=offered.length?picked:0;}else tabStep++;
  const base=tabBase,step=tabStep,request=++tabRequest,session=state.session;
  try{
    const r=await fetch('/server-chat',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:'complete',text:base,step,session})});
    const p=await r.json();
    if(!p?.ok||typeof p.text!=='string'||!state?.open||state.session!==session||request!==tabRequest)return;
    line.value=p.text;line.setSelectionRange(line.value.length,line.value.length);checkLength();
    // Every match, the one this Tab took marked and scrolled to.
    const matches=(Array.isArray(p.matches)?p.matches:[]).filter(m=>typeof m==='string');
    list(matches.map(m=>[m]),matches.length?step%matches.length:0,false);
  }catch(_){}
}
let composing=false, lastCompositionEnd=-Infinity;
line.addEventListener('compositionstart',()=>{composing=true;resetTab();});
// HTML maxlength counts UTF-16 units, but the chat resource counts code points.
const limit=Number(line.dataset.codepoints);
function checkLength(){
  let count=0;
  for(const ch of line.value){
    if(++count>limit){
      $('chat-status').textContent=tr('too_long','Shorten your message to {count} characters.',{count:limit});
      return false;
    }
  }
  $('chat-status').textContent='';
  return true;
}
line.addEventListener('compositionend',()=>{
  composing=false;lastCompositionEnd=performance.now();checkLength();suggestions();
});
function sendOnEnter(){
  if(state?.open&&!composing&&performance.now()-lastCompositionEnd>=160&&!document.querySelector('[role=dialog]')){
    void action('send');
  }
}
// The suggestions list: every match, scrolling past about seven rows. `picked`
// is the chosen one (marked, kept in view); `offered` the commands it holds
// while it is the list of what is typed, which ↑/↓ and Tab work on.
let offered=[],picked=0;
function list(rows,chosen,own){
  const out=$('suggestions'),top=out.scrollTop;out.replaceChildren();offered=[];picked=0;
  rows.forEach(([text,help],i)=>{
    const li=document.createElement('li');li.textContent=text+(help?'  '+help:'');
    if(own){
      // A click takes it, like Tab; the field keeps the focus.
      li.onmousedown=e=>e.preventDefault();
      li.onclick=()=>{recall=null;resetTab();pick(i);void complete();};
    }
    out.append(li);
  });
  if(own)offered=rows.map(r=>r[0]);
  if(Number.isFinite(top))out.scrollTop=top;
  pick(chosen);
}
function pick(i){
  const out=$('suggestions'),items=out.children||[];
  if(!items.length)return;
  picked=(i%items.length+items.length)%items.length;
  for(let n=0;n<items.length;n++){
    const on=n===picked;
    items[n].classList?.toggle('picked',on);
    items[n].setAttribute?.('aria-selected',String(on));
  }
  // Keep it in view inside the list only: the page itself never scrolls.
  const li=items[picked];
  if(Number.isFinite(li.offsetTop)&&Number.isFinite(out.clientHeight)){
    if(picked===0||li.offsetTop<out.scrollTop)out.scrollTop=picked===0?0:li.offsetTop;
    else if(li.offsetTop+li.offsetHeight>out.scrollTop+out.clientHeight)out.scrollTop=li.offsetTop+li.offsetHeight-out.clientHeight;
  }
}
// Capitals A to Z only, as the chat's script lowers them (Luau's
// string.lower): the list then holds Tab's matches, in Tab's order.
const lower=s=>s.replace(/[A-Z]+/g,m=>m.toLowerCase());
function suggestions(){
  const word=/^\/([^\s]*)$/.exec(line.value);
  if(!word){list([],0,false);return;}
  const q=lower(word[1]),was=offered[picked];
  const rows=(state?.commands||[]).filter(x=>typeof x?.name==='string'&&lower(x.name).startsWith(q)).map(s=>['/'+s.name,s.help]);
  // A new chat line redraws the page: the chosen command stays chosen.
  list(rows,Math.max(0,rows.findIndex(r=>r[0]===was)),true);
}
function present(next){
  const wasOpen=state?.open===true, wasAtBottom=log.scrollHeight-log.clientHeight-log.scrollTop<18, oldScroll=log.scrollTop;
  const stateBeforeSession=state?.session;
  state=next;form.hidden=!next.open;frame.hidden=!next.open&&!next.lines.length;
  const reopened=next.open&&(!wasOpen||stateBeforeSession!==next.session);
  if(wasOpen!==next.open||reopened){if(!next.open)window.SixMPad?.dismiss(false,false);epoch++;pending=false;resetTab();$('chat-status').textContent='';}
  log.replaceChildren();
  for(const msg of next.lines){if(!Array.isArray(msg))continue;
    const row=document.createElement('div');
    for(const p of msg){if(typeof p?.text!=='string')continue;const span=document.createElement('span');span.textContent=p.text;
      if(typeof p.color==='string'&&Object.hasOwn(tones,p.color))span.style.color=tones[p.color];
      else if(Array.isArray(p.color)&&p.color.length===3&&p.color.every(x=>Number.isFinite(x)))span.style.color='rgb('+p.color.map(x=>Math.round(Math.min(255,Math.max(0,x)))).join(',')+')';
      // An admin's tag may be bold.
      if(p.bold===true)span.style.fontWeight='700';
      row.append(span);
    }
    // A private message ("(to ...)", "(from ...)") gets a quiet cyan mark.
    if(/^\((to|from) /.test(row.textContent))row.className='private';
    log.append(row);
  }
  if(reopened){
    // A pause hides the page but keeps its input. A new edit starts empty.
    if(next.edit==null||next.edit!==lastEdit){
      line.value=typeof next.initial==='string'?next.initial:'';recall=null;draft='';
      line.setSelectionRange(line.value.length,line.value.length);
    }
    lastEdit=next.edit;line.focus();
    if(!composing)checkLength();
  }
  if(!wasOpen||wasAtBottom)toBottom();else log.scrollTop=oldScroll;
  if(tabBase===null)suggestions();
}
async function action(kind){
  if(!state?.open||(pending&&kind==='send'))return;
  if(kind==='send'&&(composing||!checkLength()))return;
  resetTab();suggestions();
  const own=++epoch;pending=true;
  try{
    const r=await fetch('/server-chat',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:kind,text:kind==='send'?line.value:'',session:state.session})});
    const payload=await r.json();
    if(own===epoch&&payload?.error)$('chat-status').textContent=payload.error;
  }catch(_){if(own===epoch)$('chat-status').textContent=tr('unreachable','Chat could not reach NextM.');}
  finally{if(own===epoch)pending=false;}
}
window.addEventListener('message',({data:d})=>{

  if(d?.type!=='sixm-server-chat')return;
  const list=x=>Array.isArray(x)?x:[];
  translate(d.text);
  present({...d,lines:list(d.lines),commands:list(d.commands),history:list(d.history)});
});
line.oninput=e=>{recall=null;resetTab();if(!composing&&!e.isComposing){checkLength();suggestions();}};
form.onsubmit=e=>{e.preventDefault();void action('send');};
$('send').onclick=()=>void action('send');
$('close').onclick=()=>void action('close');
window.addEventListener('keydown',e=>{
  if(!state?.open||e.isComposing||e.keyCode===229)return;
  // Do not rely on WebView's implicit form submission. Consume repeats too
  // so one held Enter cannot fall through to a second submit.
  if(e.key==='Enter'&&e.target===line){
    e.preventDefault();
    if(!e.repeat)sendOnEnter();
    return;
  }
  if(e.key==='Tab'&&e.target===line&&!e.shiftKey){e.preventDefault();void complete();return;}
  if(e.repeat&&e.key!=='ArrowUp'&&e.key!=='ArrowDown')return;
  if(e.key==='Escape'){e.preventDefault();void action('close');return;}
  // The spawn menu's key, when it is one that types nothing (F3): NextM
  // opens the menu, the box keeps what was typed.
  if(/^F\d{1,2}$/.test(state.spawnKey||'')&&e.key.toUpperCase()===state.spawnKey){e.preventDefault();void action('spawn');return;}
  if(e.key==='PageUp'||e.key==='PageDown'){e.preventDefault();log.scrollTop+=(e.key==='PageUp'?-1:1)*log.clientHeight*.8;return;}
  // ↑/↓ move through the suggestions while they show, unless a sent line is
  // being recalled; held, they keep moving.
  if((e.key==='ArrowUp'||e.key==='ArrowDown')&&offered.length&&recall===null){
    e.preventDefault();pick(picked+(e.key==='ArrowUp'?-1:1));return;
  }
  if(e.repeat)return;
  const sent=state.history||[];
  if(!sent.length||!['ArrowUp','ArrowDown'].includes(e.key))return;
  e.preventDefault();
  if(e.key==='ArrowUp'){if(recall===null){draft=line.value;recall=sent.length-1;}else recall=Math.max(0,recall-1);}
  else if(recall!==null){recall++;if(recall>=sent.length)recall=null;}else return;
  resetTab();line.value=recall===null?draft:sent[recall];checkLength();line.setSelectionRange(line.value.length,line.value.length);suggestions();
});


window.SixMPad?.bind(form,{
  preferred:()=>line,
  back:()=>void action('close'),
  handle(control,active,device){
    if(control==='accept'){if(device==='keyboard')sendOnEnter();else window.SixMPad.openKeyboard(line);return true;}
    if(control==='secondary'){void action('send');return true;}
    if(control==='tertiary'){log.scrollTop-=log.clientHeight*.8;return true;}
    if(control==='page_up'||control==='page_down'){
      log.scrollTop+=(control==='page_up'?-1:1)*log.clientHeight*.8;return true;
    }
    if(control==='up'||control==='down'){
      line.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,key:control==='up'?'ArrowUp':'ArrowDown'}));
      return true;
    }
    return false;
  },
});
