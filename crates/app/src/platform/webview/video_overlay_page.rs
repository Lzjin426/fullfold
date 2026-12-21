//! 视频播放页内标注浮层 `#ffnote` 的 HTML/CSS/JS 片段。
//!
//! 浮层直接叠在原生 WebView 页面右上角，视频画面始终全画幅居中、不因标注面板
//! 挤边或重载。宿主通过 `__ffVideoCmd('overlay:1'/'overlay:0'/'overlay:teardown')` 控制显隐、通过
//! `__ffNoteSync` 回填权威列表与本地化文案，并通过 `video-note-*` IPC 接入现有
//! 串行保存队列；所有动态内容只用 `textContent` 写入，不使用 HTML `maxlength`。

pub(super) const OVERLAY_CSS: &str = r#"
#ffnote{position:fixed;top:12px;right:12px;z-index:20;width:min(292px,calc(100% - 24px));max-height:calc(100% - 24px);display:flex;font:12px/1.45 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei UI",sans-serif;color:var(--ffn-fg);-webkit-font-smoothing:antialiased;outline:none;pointer-events:auto}
#ffnote[hidden],#ffnote [hidden]{display:none!important}
#ffnote.ffnote-dark{--ffn-fg:#f4f5f7;--ffn-fg2:rgba(244,245,247,.67);--ffn-fg3:rgba(244,245,247,.45);--ffn-glass:rgba(25,27,34,.66);--ffn-card:rgba(255,255,255,.075);--ffn-card-hover:rgba(255,255,255,.12);--ffn-border:rgba(255,255,255,.17);--ffn-input:rgba(0,0,0,.30);--ffn-accent:#6aa9ff;--ffn-accent-soft:rgba(106,169,255,.18);--ffn-danger:#ff7b7b;--ffn-shadow:0 14px 40px rgba(0,0,0,.42)}
#ffnote.ffnote-light{--ffn-fg:#1b1f27;--ffn-fg2:rgba(27,31,39,.68);--ffn-fg3:rgba(27,31,39,.45);--ffn-glass:rgba(250,250,252,.74);--ffn-card:rgba(15,20,30,.05);--ffn-card-hover:rgba(15,20,30,.09);--ffn-border:rgba(20,24,32,.14);--ffn-input:rgba(255,255,255,.72);--ffn-accent:#0a68ff;--ffn-accent-soft:rgba(10,104,255,.12);--ffn-danger:#cf2f2f;--ffn-shadow:0 14px 36px rgba(20,24,32,.22)}
#ffnote-card{display:flex;flex-direction:column;gap:7px;width:100%;max-height:100%;padding:10px;border-radius:16px;border:1px solid var(--ffn-border);background:var(--ffn-glass);backdrop-filter:blur(24px) saturate(1.55);-webkit-backdrop-filter:blur(24px) saturate(1.55);box-shadow:var(--ffn-shadow);overflow:hidden}
#ffnote-head{display:flex;align-items:center;gap:6px;min-height:22px}
#ffnote-title{font-size:12.5px;font-weight:600;color:var(--ffn-fg)}
#ffnote-count{font-size:11px;color:var(--ffn-fg3)}
#ffnote-count.ffnote-over{color:var(--ffn-danger)}
.ffnote-spacer{flex:1 1 auto}
.ffnote-icon{flex:0 0 auto;width:22px;height:22px;border-radius:6px;display:flex;align-items:center;justify-content:center;font-size:13px;line-height:1;color:var(--ffn-fg2);cursor:pointer;user-select:none}
.ffnote-icon:hover{background:var(--ffn-card-hover);color:var(--ffn-fg)}
.ffnote-icon.ffnote-danger:hover{color:var(--ffn-danger)}
#ffnote-list{display:flex;flex-direction:column;gap:6px;min-height:0;overflow-y:auto;padding-right:1px}
#ffnote-list::-webkit-scrollbar{width:5px}
#ffnote-list::-webkit-scrollbar-thumb{background:var(--ffn-border);border-radius:999px}
.ffnote-item{display:flex;flex-direction:column;gap:4px;padding:8px;border-radius:8px;background:var(--ffn-card);border:1px solid transparent;cursor:pointer}
.ffnote-item:hover{background:var(--ffn-card-hover)}
.ffnote-item.ffnote-selected{border-color:var(--ffn-accent)}
.ffnote-item.ffnote-pending{opacity:.62;cursor:default}
.ffnote-item-head{display:flex;align-items:center;gap:2px}
.ffnote-time{font-size:11px;color:var(--ffn-fg3);font-variant-numeric:tabular-nums}
.ffnote-text{font-size:12.5px;line-height:1.5;color:var(--ffn-fg);white-space:pre-wrap;overflow-wrap:anywhere}
#ffnote-empty{font-size:12px;line-height:1.5;color:var(--ffn-fg3);padding:4px 2px}
#ffnote-editor{display:flex;flex-direction:column;gap:6px}
#ffnote-editor-meta{font-size:11px;color:var(--ffn-fg3);font-variant-numeric:tabular-nums}
.ffnote-input{width:100%;min-height:84px;max-height:180px;resize:vertical;padding:8px;border-radius:8px;border:1px solid var(--ffn-border);background:var(--ffn-input);color:var(--ffn-fg);font-family:inherit;font-size:12.5px;line-height:1.5;outline:none;box-sizing:border-box}
.ffnote-input:focus{border-color:var(--ffn-accent)}
.ffnote-input::placeholder{color:var(--ffn-fg3)}
.ffnote-error,#ffnote-msg{font-size:11px;line-height:1.4;color:var(--ffn-danger);overflow-wrap:anywhere}
.ffnote-editor-foot{display:flex;align-items:center;gap:6px}
#ffnote-counter{font-size:11px;color:var(--ffn-fg3);font-variant-numeric:tabular-nums}
#ffnote-counter.ffnote-over{color:var(--ffn-danger)}
.ffnote-btn{height:24px;padding:0 9px;border-radius:6px;border:1px solid var(--ffn-border);display:flex;align-items:center;justify-content:center;font-size:11.5px;color:var(--ffn-fg2);cursor:pointer;user-select:none}
.ffnote-btn:hover{background:var(--ffn-card-hover);color:var(--ffn-fg)}
.ffnote-btn-primary{background:var(--ffn-accent-soft);border-color:transparent;color:var(--ffn-accent)}
.ffnote-btn.ffnote-busy{opacity:.5;pointer-events:none}
#ffnote-foot{display:flex;align-items:center}
#ffnote-add{width:100%;min-height:28px;padding:0 8px;border-radius:8px;display:flex;align-items:center;gap:6px;font-size:11.5px;color:var(--ffn-fg2);cursor:pointer;user-select:none}
#ffnote-add:hover{background:var(--ffn-card-hover);color:var(--ffn-fg)}
"#;

pub(super) const OVERLAY_HTML: &str = r#"<div id="ffnote" class="ffnote-dark" role="dialog" aria-label="" tabindex="-1" hidden>
  <div id="ffnote-card">
    <div id="ffnote-head">
      <span id="ffnote-title"></span>
      <span id="ffnote-count"></span>
      <span class="ffnote-spacer"></span>
      <div id="ffnote-close" class="ffnote-icon" role="button" tabindex="0">×</div>
    </div>
    <div id="ffnote-list"></div>
    <div id="ffnote-empty" hidden></div>
    <div id="ffnote-msg" role="alert" hidden></div>
    <div id="ffnote-editor" hidden>
      <div id="ffnote-editor-meta"></div>
      <textarea id="ffnote-input" class="ffnote-input" rows="4" spellcheck="false"></textarea>
      <div id="ffnote-error" role="alert" hidden></div>
      <div class="ffnote-editor-foot">
        <span id="ffnote-counter"></span>
        <span class="ffnote-spacer"></span>
        <div id="ffnote-cancel" class="ffnote-btn" role="button" tabindex="0"></div>
        <div id="ffnote-save" class="ffnote-btn ffnote-btn-primary" role="button" tabindex="0"></div>
      </div>
    </div>
    <div id="ffnote-foot">
      <div id="ffnote-add" role="button" tabindex="0"></div>
    </div>
  </div>
</div>"#;

pub(super) const OVERLAY_JS: &str = r#"
var ffnEl=document.getElementById('ffnote'),ffnCard=document.getElementById('ffnote-card'),
ffnTitle=document.getElementById('ffnote-title'),ffnCount=document.getElementById('ffnote-count'),
ffnCloseBtn=document.getElementById('ffnote-close'),ffnList=document.getElementById('ffnote-list'),
ffnEmpty=document.getElementById('ffnote-empty'),ffnMsg=document.getElementById('ffnote-msg'),
ffnEditor=document.getElementById('ffnote-editor'),ffnMeta=document.getElementById('ffnote-editor-meta'),
ffnInput=document.getElementById('ffnote-input'),ffnError=document.getElementById('ffnote-error'),
ffnCounter=document.getElementById('ffnote-counter'),ffnCancel=document.getElementById('ffnote-cancel'),
ffnSave=document.getElementById('ffnote-save'),ffnAdd=document.getElementById('ffnote-add');
var ffn={open:false,notes:[],selected:null,draft:null,labels:{},maxChars:800,maxNotes:200,
  totalCount:0,theme:'dark',editing:false,editId:null,editAt:0,
  pendingSaveOp:null,pendingDeleteOp:null,pendingDeleteId:null,error:'',opSeq:0,
  pausedForEdit:false,autoPausePending:false};
function ffnFmt(ms){ms=Math.max(0,Math.floor(ms||0));var t=Math.floor(ms/100);var d=t%10;var s=Math.floor(t/10);var m=Math.floor(s/60);s=s%60;return m+':'+(s<10?'0':'')+s+'.'+d;}
function ffnOpId(){ffn.opSeq+=1;return 'op'+ffn.opSeq+'_'+Date.now().toString(36);}
function ffnInNote(t){return !!(t&&t.closest&&t.closest('#ffnote'));}
function ffnInInput(t){return !!(t&&(t.id==='ffnote-input'||t.tagName==='TEXTAREA'||t.tagName==='INPUT'||t.isContentEditable||(t.closest&&t.closest('input,textarea,[contenteditable=true]'))));}
function ffnLabels(){return ffn.labels||{};}
function ffnApplyLabels(){
  var l=ffnLabels();
  ffnTitle.textContent=l.title||'';ffnEl.setAttribute('aria-label',l.title||'');
  ffnCloseBtn.setAttribute('aria-label',l.close||'');ffnCloseBtn.title=l.close||'';
  ffnEmpty.textContent=l.empty||'';
  ffnInput.setAttribute('placeholder',l.placeholder||'');
  ffnInput.setAttribute('aria-label',l.placeholder||'');
  ffnCancel.textContent=l.cancel||'';ffnSave.textContent=l.save||'';
  ffnAdd.textContent=(ffnHasDraft()?l.continue:l.add)||'';
}
function ffnHasDraft(){return !!(ffn.draft&&(ffn.draft.edit_id||String(ffn.draft.text||'').trim()));}
function ffnCountChars(){return Array.from(String(ffnInput.value||'').trim()).length;}
function ffnUpdateCounter(){
  var n=ffnCountChars();ffnCounter.textContent=n+'/'+ffn.maxChars;
  ffnCounter.className=n>ffn.maxChars?'ffnote-over':'';
  ffnCount.className=ffn.totalCount>ffn.maxNotes?'ffnote-over':'';
}
function ffnSetError(msg){ffn.error=msg||'';ffnError.textContent=ffn.error;ffnError.hidden=!ffn.error;}
function ffnSetMsg(msg){ffnMsg.textContent=msg||'';ffnMsg.hidden=!msg;}
function ffnRender(){
  ffnApplyLabels();
  ffnEl.className=ffn.theme==='light'?'ffnote-light':'ffnote-dark';
  ffnEl.hidden=!ffn.open;
  if(!ffn.open)return;
  ffnCount.textContent=ffn.totalCount+'/'+ffn.maxNotes;
  ffnUpdateCounter();
  while(ffnList.firstChild)ffnList.removeChild(ffnList.firstChild);
  ffnList.hidden=ffn.notes.length===0;
  ffnEmpty.hidden=ffn.notes.length!==0;
  var l=ffnLabels();
  for(var i=0;i<ffn.notes.length;i++){
    var n=ffn.notes[i]||{};
    var id=String(n.id||'');
    var item=document.createElement('div');
    item.className='ffnote-item'+(ffn.selected===id?' ffnote-selected':'')+(ffn.pendingDeleteId===id?' ffnote-pending':'');
    item.setAttribute('data-id',id);
    var head=document.createElement('div');head.className='ffnote-item-head';
    var time=document.createElement('span');time.className='ffnote-time';time.textContent=n.at||ffnFmt(n.at_ms||0);
    var sp1=document.createElement('span');sp1.className='ffnote-spacer';
    var edit=document.createElement('div');edit.className='ffnote-icon';edit.setAttribute('role','button');edit.setAttribute('tabindex','0');
    edit.setAttribute('data-act','edit');edit.setAttribute('data-id',id);edit.setAttribute('aria-label',l.edit||'');edit.title=l.edit||'';edit.textContent='✎';
    var del=document.createElement('div');del.className='ffnote-icon ffnote-danger';del.setAttribute('role','button');del.setAttribute('tabindex','0');
    del.setAttribute('data-act','delete');del.setAttribute('data-id',id);del.setAttribute('aria-label',l.delete||'');del.title=l.delete||'';del.textContent='🗑';
    head.appendChild(time);head.appendChild(sp1);head.appendChild(edit);head.appendChild(del);
    var text=document.createElement('div');text.className='ffnote-text';text.textContent=String(n.text||'');
    item.appendChild(head);item.appendChild(text);
    ffnList.appendChild(item);
  }
  ffnEditor.hidden=!ffn.editing;
  ffnAdd.hidden=ffn.editing;
  if(ffn.editing){
    ffnMeta.textContent=ffnFmt(ffn.editAt);
    ffnSave.className='ffnote-btn ffnote-btn-primary'+(ffn.pendingSaveOp?' ffnote-busy':'');
    ffnInput.disabled=!!ffn.pendingSaveOp;
    ffnUpdateCounter();
  }
}
function ffnLocalDraft(){
  var text=String(ffnInput.value||'');
  if(!String(text).trim())return null;
  return {edit_id:ffn.editId||null,at_ms:ffn.editAt||0,text:text};
}
function ffnClearEditPause(){ffn.pausedForEdit=false;ffn.autoPausePending=false;}
function ffnPauseForEdit(){
  var wasPlaying=!v.paused&&!v.ended;
  if(wasPlaying){ffn.pausedForEdit=true;ffn.autoPausePending=true;}
  try{v.pause();}catch(e){}
}
function ffnResumeAfterEdit(){
  var should=!!ffn.pausedForEdit;
  ffnClearEditPause();
  if(should&&v.paused&&!v.ended){
    try{var p=v.play();if(p&&p.catch)p.catch(function(){});}catch(e){}
  }
}
function ffnPostEditing(){ipc({type:'video-note-editing',editing:ffn.editing});}
function ffnStash(){
  if(!ffn.editing||ffn.pendingSaveOp)return;
  ipc({type:'video-note-stash',note_id:ffn.editId||null,at_ms:ffn.editAt||0,text:String(ffnInput.value||'')});
}
function ffnFlushStash(){
  if(!ffn.editing||ffn.pendingSaveOp)return;
  ffn.draft=ffnLocalDraft();ffnStash();
}
function ffnFlush(id){
  var editing=!!ffn.editing,pendingSave=!!ffn.pendingSaveOp;
  if(editing&&!pendingSave)ffn.draft=ffnLocalDraft();
  ipc({type:'video-note-flush',flush_id:id,editing:editing,pending_save:pendingSave,
    note_id:editing?(ffn.editId||null):null,at_ms:editing?(ffn.editAt||0):0,
    text:editing?String(ffnInput.value||''):''});
}
function ffnOpenEditor(editId,atMs,text){
  ffn.editing=true;ffn.editId=editId||null;ffn.editAt=Math.max(0,Math.round(atMs||0));
  ffnInput.value=text||'';ffnInput.disabled=false;ffn.pendingSaveOp=null;
  ffnSetError('');ffnSetMsg('');
  ffnRender();ffnPostEditing();
  try{ffnInput.focus();if(ffnInput.setSelectionRange){var n=ffnInput.value.length;ffnInput.setSelectionRange(n,n);}}catch(e){}
}
function ffnCloseEditor(sendEditState,resumePlayback){
  ffn.editing=false;ffn.editId=null;ffn.editAt=0;ffn.pendingSaveOp=null;
  ffnInput.disabled=false;ffnSetError('');ffnRender();
  if(sendEditState!==false)ffnPostEditing();
  if(resumePlayback===false)ffnClearEditPause();else ffnResumeAfterEdit();
}
function ffnEscEditor(){
  if(!ffn.editing)return;
  ffnStash();ffn.draft=ffnLocalDraft();ffnCloseEditor(true);
  try{ffnAdd.focus();}catch(e){}
}
function ffnCancelEditor(){
  if(!ffn.editing||ffn.pendingSaveOp)return;
  ipc({type:'video-note-stash',note_id:ffn.editId||null,at_ms:ffn.editAt||0,text:''});
  ffn.draft=null;ffnCloseEditor(true);ffnRestoreParked();
  try{ffnAdd.focus();}catch(e){}
}
function ffnSubmit(){
  if(!ffn.editing||ffn.pendingSaveOp)return;
  var op=ffnOpId();ffn.pendingSaveOp=op;ffnSetError('');ffnSetMsg('');
  ffnRender();
  if(ffn.editId)ipc({type:'video-note-update',op_id:op,note_id:ffn.editId,text:String(ffnInput.value||'')});
  else ipc({type:'video-note-add',op_id:op,at_ms:ffn.editAt||0,text:String(ffnInput.value||'')});
}
function ffnAddClick(){
  if(ffn.editing||!ffn.open)return;
  if(ffnHasDraft()){
    ffnPauseForEdit();
    ffnOpenEditor(ffn.draft.edit_id||null,ffn.draft.at_ms||0,ffn.draft.text||'');
    return;
  }
  ffnPauseForEdit();
  var at=Math.max(0,Math.round(progressTime()*1000));
  ffnOpenEditor(null,at,'');
}
// Keep interrupted drafts by note ID for the lifetime of this media page.
var ffnParked=new Map(),ffnSwitch=null,ffnTrigger=null;
function ffnRestoreParked(){
  var old=ffnParked.values().next().value;
  if(!old)return;
  ffnParked.delete(old.edit_id||null);ffn.draft=old;
  ipc({type:'video-note-stash',note_id:old.edit_id||null,at_ms:old.at_ms||0,text:old.text||''});
  ffnRender();
}
function ffnEditClick(id){
  if(ffn.editing||!id)return;
  var note=ffn.notes.find(function(n){return String(n.id)===id;});
  if(!note)return;
  if(ffnHasDraft()&&ffn.draft.edit_id!==id){
    if(ffnSwitch!==id){
      ffnSwitch=id;
      var zh=/[\u3400-\u9fff]/.test(ffnLabels().continue||'');
      ffnSetMsg(ffnFmt(ffn.draft.at_ms)+(zh?' 的草稿将保留。再次点击编辑以切换到 ':' draft kept. Click Edit again to switch to ')+ffnFmt(note.at_ms));
      return;
    }
    ffnParked.set(ffn.draft.edit_id||null,ffn.draft);
  }
  ffnSwitch=null;
  var draft=ffnHasDraft()&&ffn.draft.edit_id===id?ffn.draft:ffnParked.get(id);
  ffnParked.delete(id);
  ffnPauseForEdit();
  ffnOpenEditor(id,note.at_ms||0,draft?draft.text:note.text||'');
}
function ffnDeleteClick(id){
  if(ffn.pendingDeleteOp||!id)return;
  var op=ffnOpId();ffn.pendingDeleteOp=op;ffn.pendingDeleteId=id;ffnSetMsg('');ffnRender();
  ipc({type:'video-note-delete',op_id:op,note_id:id});
}
function ffnSelectClick(id){
  if(ffn.editing)return;
  var note=null;for(var i=0;i<ffn.notes.length;i++){if(String(ffn.notes[i].id)===id){note=ffn.notes[i];break;}}
  if(!note)return;
  ffn.selected=id;ffnSetMsg('');ffnRender();
  ipc({type:'video-note-jump',note_id:id});
}
function ffnRequestClose(){
  if(ffn.editing){ffn.draft=ffnLocalDraft();ffnStash();ffnCloseEditor(true);}
  ipc({type:'video-note-close'});
}
ffnCard.addEventListener("click",function(e){
  var t=e.target;
  if(ffnInNote(t)&&t.closest){
    if(t.closest('#ffnote-close')){e.preventDefault();ffnRequestClose();return;}
    if(t.closest('#ffnote-cancel')){e.preventDefault();ffnCancelEditor();return;}
    if(t.closest('#ffnote-save')){e.preventDefault();ffnSubmit();return;}
    if(t.closest('#ffnote-add')){e.preventDefault();ffnAddClick();return;}
    var act=t.closest('[data-act]');
    if(act){
      e.preventDefault();
      var id=act.getAttribute('data-id')||'';
      var kind=act.getAttribute('data-act')||'';
      if(kind==='edit')ffnEditClick(id);
      else if(kind==='delete')ffnDeleteClick(id);
      return;
    }
    if(t.closest('.ffnote-item')){var it=t.closest('.ffnote-item');ffnSelectClick(it.getAttribute('data-id')||'');}
  }
});
ffnEl.addEventListener("keydown",function(e){
  if(e.isComposing||e.keyCode===229)return;
  if(e.key==='Escape'&&!e.isComposing){
    e.preventDefault();e.stopPropagation();
    if(ffn.editing)ffnEscEditor();else ffnRequestClose();
    return;
  }
  var t=e.target;
  var onButton=!!(t&&t.closest&&t.closest('[role=button]'));
  if(onButton&&(e.key==='Enter'||e.key===' ')){
    e.preventDefault();e.stopPropagation();t.click();
    return;
  }
  if(ffn.editing){
    if((e.ctrlKey||e.metaKey)&&(e.key==='Enter'||e.key==='Return')){
      e.preventDefault();e.stopPropagation();ffnSubmit();
    }
  }
});
ffnInput.addEventListener('input',function(){
  ffnUpdateCounter();
  if(!ffn.editing)return;
  ffn.draft=ffnLocalDraft();ffnStash();
});
ffnInput.addEventListener('focus',function(){
  if(ffn.editing&&!v.paused&&!v.ended)ffnPauseForEdit();
});
ffnInput.addEventListener('blur',ffnFlushStash);
ffnInput.addEventListener('keydown',function(e){
  if(e.isComposing||e.keyCode===229)return;
  if(e.key==='Escape'&&!e.isComposing){e.preventDefault();e.stopPropagation();ffnEscEditor();}
  else if((e.ctrlKey||e.metaKey)&&(e.key==='Enter'||e.key==='Return')){e.preventDefault();e.stopPropagation();ffnSubmit();}
});
window.addEventListener('blur',ffnFlushStash);
window.addEventListener('pagehide',ffnFlushStash);
window.addEventListener('beforeunload',ffnFlushStash);
// 用户手动改变播放状态时取消“编辑触发自动暂停”标记，避免退出编辑后误恢复/误暂停。
v.addEventListener('play',function(){if(typeof ffn!=='undefined'&&ffn)ffnClearEditPause();});
v.addEventListener('pause',function(){
  if(typeof ffn==='undefined'||!ffn)return;
  if(ffn.autoPausePending){ffn.autoPausePending=false;return;}
  ffnClearEditPause();
});
if(document.addEventListener){
  document.addEventListener('visibilitychange',function(){
    if(document.hidden||document.visibilityState==='hidden')ffnFlushStash();
  });
}
function ffnOpen(){
  if(!ffn.open)ffnTrigger=document.activeElement;
  ffn.open=true;ffnSetMsg('');ffnRender();
  try{ffnEl.focus();}catch(e){}
}
function ffnClose(suppressResume){
  if(ffn.editing){ffn.draft=ffnLocalDraft();ffnStash();ffnCloseEditor(true,suppressResume!==true);}
  else if(suppressResume===true)ffnClearEditPause();
  ffn.open=false;ffnSetMsg('');ffnRender();
  if(suppressResume!==true)ffnResumeAfterEdit();
  ffnSwitch=null;
  try{if(ffnTrigger&&ffnTrigger.isConnected&&!ffnInNote(ffnTrigger))ffnTrigger.focus();
    else if(ffnInNote(document.activeElement))document.activeElement.blur();}catch(e){}
}
window.__ffNoteSync=function(payload,gen){
  if(gen!==ffnGen||!payload||typeof payload!=='object')return;
  ffn.theme=payload.theme==='light'?'light':'dark';
  ffn.labels=payload.labels||{};
  ffn.notes=Array.isArray(payload.notes)?payload.notes:[];
  ffn.selected=payload.selected||null;
  ffn.totalCount=Math.max(0,Number(payload.total_count)||0);
  ffn.maxChars=Math.max(1,Number(payload.max_chars)||800);
  ffn.maxNotes=Math.max(1,Number(payload.max_notes)||200);
  if(!ffn.editing)ffn.draft=payload.draft||null;
  if(ffn.editing&&ffn.editId&&!ffn.notes.some(function(n){return String(n.id)===ffn.editId;})){
    ffnSetError(ffnLabels().missing||'');
  }
  ffnRender();
};
window.__ffNoteResult=function(opId,ok,msg,gen){
  if(gen!==ffnGen)return;
  if(opId&&opId===ffn.pendingDeleteOp){
    ffn.pendingDeleteOp=null;ffn.pendingDeleteId=null;
    if(!ok)ffnSetMsg(msg||'');else ffnSetMsg('');
    ffnRender();return;
  }
  if(opId&&opId===ffn.pendingSaveOp){
    ffn.pendingSaveOp=null;ffnInput.disabled=false;
    if(ok){ffn.draft=null;ffnCloseEditor(true);ffnRestoreParked();try{ffnAdd.focus();}catch(e){}}
    else{ffnSetError(msg||'');ffnRender();try{ffnInput.focus();}catch(e){}}
  }
};
window.__ffNoteState=function(){return ffn;};
"#;
