/* Shared browser-side menu primitives. Native NextM owns input capture. */
(() => {
  'use strict';
  const editable=target=>!!target?.closest?.('input, select, textarea, [contenteditable="true"]');
  function createShell(root){
    const parts=[...root.querySelectorAll('[data-menu-screen]')];
    const names=new Set(parts.map(p=>p.dataset.menuScreen));
    let base=null,stack=[],openers=[];
    const current=()=>stack.at(-1)||base;
    function show(){root.dataset.menuRoute=current()||'';for(const p of parts)p.hidden=p.dataset.menuScreen!==current();}
    function focus(el){if(!el?.isConnected||el.closest('[hidden]'))return false;el.focus({preventScroll:true});return true;}
    function focusScreen(){for(const p of parts){if(!p.hidden&&focus(p.querySelector('[data-menu-focus]')))return;}}
    return Object.freeze({
      current,
      setBase(name){if(!names.has(name))return false;if(base!==name){base=name;stack=[];openers=[];}show();return true;},
      push(name,from=document.activeElement){if(!base||!names.has(name)||name===base||stack.includes(name))return false;stack.push(name);openers.push(from);show();focusScreen();return true;},
      back(){if(!stack.length)return false;stack.pop();const from=openers.pop();show();if(!focus(from))focusScreen();return true;},
      reset(){base=null;stack=[];openers=[];show();},
    });
  }
  function createActions({onBusy,onError,request}={}){
    let epoch=0,busy=false;
    const transport=request||(async(route,data)=>{
      const r=await fetch('/'+route,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(data)});
      if(!r.ok)throw new Error('menu callback failed');return r.json();
    });
    return Object.freeze({
      reset(){epoch++;busy=false;},
      async run(route,body={}, {interrupt=false}={}){
        if((busy&&!interrupt)||!/^[a-z][a-z0-9_.-]{0,95}$/.test(route))return;
        const own=++epoch;busy=true;onBusy?.(true);
        try{const result=await transport(route,body);if(own===epoch&&result?.error)onError?.(route,result.error);return own===epoch?result:undefined;}
        catch(_){if(own===epoch)onError?.(route,'Could not contact NextM. Try again or open Classic view.');}
        finally{if(own===epoch){busy=false;onBusy?.(false);}}
      },
    });
  }
  // The page's words in the player's language: `text` is key -> words, and an
  // element names its key in data-t (its text), data-t-placeholder or
  // data-t-label (aria-label). A key not given shows the page's own English,
  // kept the first time, so going back to English needs no reload.
  const ATTRS=[['t',null],['tPlaceholder','placeholder'],['tLabel','aria-label']];
  function translate(root,text){
    if(!text||typeof text!=='object')return 0;
    let n=0;
    for(const [key,attr] of ATTRS){
      const sel='[data-'+key.replace(/[A-Z]/g,c=>'-'+c.toLowerCase())+']';
      for(const el of root.querySelectorAll(sel)){
        const keep='en'+key[0].toUpperCase()+key.slice(1);
        if(el.dataset[keep]===undefined)el.dataset[keep]=attr?(el.getAttribute(attr)??''):el.textContent;
        const words=typeof text[el.dataset[key]]==='string'?text[el.dataset[key]]:el.dataset[keep];
        if(attr){if(el.getAttribute(attr)!==words)el.setAttribute(attr,words);}
        else if(el.textContent!==words)el.textContent=words;
        n++;
      }
    }
    return n;
  }
  Object.defineProperty(window,'SixMMenu',{value:Object.freeze({createShell,createActions,editable,translate})});
})();
