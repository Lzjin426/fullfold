
(function(){
var v=document.getElementById('v'),wrap=document.getElementById('wrap'),err=document.getElementById('err');
var vid="v1",resumeSec=0.000,sought=false,lastSent=-1,lastPrefs='';
var initVol=75,initRate=100,spds=[50,75,100,125,150,200];
v.volume=Math.max(0,Math.min(1,initVol/100));
v.muted=false;
v.playbackRate=initRate/100;
function ipc(obj){obj.video_id=vid;obj.generation=7;try{if(window.ipc&&window.ipc.postMessage){window.ipc.postMessage(JSON.stringify(obj));}}catch(e){}}
function postSec(t){ipc({type:'video-progress',sec:t});}
function postState(){ipc({type:'video-state',playing:!v.paused&&!v.ended});}
function progressTime(){return v.ended?0:v.currentTime;}
function postPauseCapture(id){var t=progressTime();if(!isFinite(t)||t<0)return;ipc({type:'video-paused',capture_id:id,sec:t});}
function sendProg(force){var t=progressTime();if(!isFinite(t)||t<0)return;if(!force&&Math.abs(t-lastSent)<0.10)return;lastSent=t;postSec(t);}
function savePrefs(){
  var vol=Math.max(0,Math.min(100,Math.round(v.volume*100)));
  var muted=!!v.muted;
  var rate=Math.round(v.playbackRate*100);
  var key=vol+'|'+muted+'|'+rate;
  if(key===lastPrefs)return;
  lastPrefs=key;
  ipc({type:'video-prefs',volume:vol,muted:muted,rate_x100:rate});
}
function applyResume(){if(sought||!(resumeSec>0.05))return;sought=true;try{if(!isFinite(v.duration)||resumeSec<Math.max(0,v.duration-0.5))v.currentTime=resumeSec;}catch(e){}}
function togglePlay(){if(typeof ffnClearEditPause==='function')ffnClearEditPause();if(v.paused){v.play().catch(function(){});}else{v.pause();}}
// 容器已按物理像素围绕真实比例贴合；仅剩亚像素取整误差时直接铺满避免 contain 留出底色细线，
// 极端比例（例如元数据钳制）仍保留 contain 不裁切真实画面。
function syncFit(){
  if(!v.style||!v.videoWidth||!v.videoHeight)return;
  var cw=v.clientWidth,ch=v.clientHeight;
  if(cw<1||ch<1)return;
  var ca=cw/ch,va=v.videoWidth/v.videoHeight;
  var close=Math.abs(ca-va)<=Math.max(0.01,va*0.02);
  v.style.objectFit=close?'fill':'contain';
}
window.addEventListener('resize',syncFit);
// 宿主按滚动可见交集收敛 native surface bounds 后，把完整视频块尺寸与上移量下发到页面；
// 原生 surface 自身负责裁剪，页面内固定浮层不受影响。
window.__ffSetGeometry=function(fw,fh,hiddenTop,scale){
  if(!isFinite(fw)||!isFinite(fh)||fw<=0||fh<=0){
    wrap.style.left='0px';wrap.style.top='0px';wrap.style.width='100%';wrap.style.height='100%';
    syncFit();
    return;
  }
  var hidden=isFinite(hiddenTop)?Math.max(0,hiddenTop):0;
  wrap.style.left='0px';
  wrap.style.top=(-hidden)+'px';
  // CSS 像素按逻辑尺寸书写；WebView2 的 rasterization scale 已把逻辑像素换算为物理像素。
  wrap.style.width=fw+'px';
  wrap.style.height=fh+'px';
  syncFit();
};
// 原生 WebView 盖在 GPUI 正文之上时，指针停在视频区域的滚轮/触控板滚动改为回传宿主，
// 由宿主驱动正文滚动；视频页自身不滚动、不暂停、不重载。
// 浮层内的列表/长文本使用原生滚动，不参与宿主滚轮接力。
function fnWheelInOverlay(target){
  return !!(typeof ffn!=='undefined'&&ffn&&ffn.open&&ffnInNote(target));
}
var wheelAccum=0,wheelQueued=false;
function flushWheel(){
  wheelQueued=false;
  var dy=wheelAccum;wheelAccum=0;
  if(!isFinite(dy)||Math.abs(dy)<0.1)return;
  ipc({type:'video-scroll',dy:Math.max(-600,Math.min(600,dy))});
}
window.addEventListener('wheel',function(e){
  if(fnWheelInOverlay(e.target))return;
  if(e.ctrlKey)return;
  var dy=e.deltaY||0;
  if(e.deltaMode===1)dy*=33;
  else if(e.deltaMode===2)dy*=Math.max(120,window.innerHeight||600);
  if(!isFinite(dy)||dy===0)return;
  e.preventDefault();
  wheelAccum=Math.max(-1200,Math.min(1200,wheelAccum+dy));
  if(!wheelQueued){
    wheelQueued=true;
    if(window.requestAnimationFrame)window.requestAnimationFrame(flushWheel);
    else setTimeout(flushWheel,16);
  }
},{passive:false});
function seekBy(d){if(!isFinite(v.duration))return;v.currentTime=Math.max(0,Math.min(v.duration,v.currentTime+d));sendProg(true);}
function adjustVol(d){var nv=Math.max(0,Math.min(100,Math.round(v.volume*100)+d));v.volume=nv/100;v.muted=nv===0;savePrefs();}
function toggleMute(){if(v.muted){v.muted=false;if(v.volume===0)v.volume=0.5;}else{v.muted=true;}savePrefs();}
function cycleSpd(){
  var cur=Math.round(v.playbackRate*100),ix=0,best=1e9;
  for(var i=0;i<spds.length;i++){var diff=Math.abs(spds[i]-cur);if(diff<best){best=diff;ix=i;}}
  v.playbackRate=spds[(ix+1)%spds.length]/100;
  savePrefs();
}
var ffnGen=7;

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

window.__ffVideoCmd=function(cmd){
  if(cmd==='toggle')togglePlay();
  else if(cmd==='pause'){if(typeof ffnClearEditPause==='function')ffnClearEditPause();v.pause();sendProg(true);}
  else if(cmd.indexOf('pausecap:')===0){
    var id=parseFloat(cmd.slice(9));
    if(isFinite(id)&&id>=0&&Math.floor(id)===id){
      // 无论此前是否已暂停都立即回传精确 currentTime；真实 0 秒同样有效。
      if(typeof ffnClearEditPause==='function')ffnClearEditPause();
      v.pause();
      postPauseCapture(id);
    }
  }
  else if(cmd==='seek:-5')seekBy(-5);
  else if(cmd==='seek:+5')seekBy(5);
  else if(cmd==='vol:+5')adjustVol(5);
  else if(cmd==='vol:-5')adjustVol(-5);
  else if(cmd==='mute')toggleMute();
  else if(cmd==='speed')cycleSpd();
  else if(cmd==='overlay:1')ffnOpen();
  else if(cmd==='overlay:0')ffnClose(false);
  else if(cmd==='overlay:teardown')ffnClose(true);
  else if(cmd==='overlay:add')ffnAddClick();
  else if(cmd.indexOf('overlay:flush:')===0){
    var fid=parseFloat(cmd.slice(14));
    if(isFinite(fid)&&fid>0&&Math.floor(fid)===fid)ffnFlush(fid);
  }
  else if(cmd.indexOf('seekms:')===0){
    var ms=parseFloat(cmd.slice(7));
    if(isFinite(ms)&&ms>=0){
      var sec=ms/1000;
      if(isFinite(v.duration)&&v.duration>0)sec=Math.min(v.duration,sec);
      v.currentTime=sec;sendProg(true);
    }
  }
};
function lightbox(type){sendProg(true);ipc({type:type,sec:progressTime()});}
function nativePresentation(){return document.fullscreenElement||v.webkitDisplayingFullscreen
  ||(v.webkitPresentationMode&&v.webkitPresentationMode!=='inline');}
if(true){
  wrap.addEventListener('contextmenu',function(e){
    if(e.defaultPrevented||nativePresentation())return;
    e.preventDefault();ipc({type:'video-contextmenu',x:e.clientX,y:e.clientY});
  });
  v.addEventListener('dblclick',function(e){
    if(e.defaultPrevented||e.button!==0||nativePresentation())return;
    var r=v.getBoundingClientRect(),y=e.clientY-r.top;
    // Native shadow controls can retarget events to <video>. Leave their top
    // and bottom strips, including the macOS volume popover, to the browser.
    if(y<80||r.height-y<100)return;
    e.preventDefault();lightbox('video-toggle-lightbox');
  });
}
window.addEventListener('keydown',function(e){
  if(e.defaultPrevented||e.ctrlKey||e.metaKey||e.altKey||nativePresentation())return;
  if(ffn.open&&e.key==='Escape'&&!e.isComposing){
    e.preventDefault();e.stopPropagation();
    if(ffn.editing)ffnEscEditor();else ffnRequestClose();
    return;
  }
  if(ffn.open&&(ffn.editing||ffnInInput(e.target)))return;
  if(e.key==='m'||e.key==='M')toggleMute();
  else if(true&&!e.repeat&&(e.key==='f'||e.key==='F'))lightbox('video-toggle-lightbox');
  else if(true&&e.key==='Escape')lightbox('video-close-lightbox');
  else if(e.target!==v&&document.activeElement!==v){
    if(e.key===' '){e.preventDefault();togglePlay();}
    else if(e.key==='ArrowLeft'){e.preventDefault();seekBy(-5);}
    else if(e.key==='ArrowRight'){e.preventDefault();seekBy(5);}
    else if(e.key==='ArrowUp'){e.preventDefault();adjustVol(5);}
    else if(e.key==='ArrowDown'){e.preventDefault();adjustVol(-5);}
  }
});
v.addEventListener('error',function(){err.style.display='block';});
var clickTimer=0;
v.addEventListener('click',function(e){{
  if(e.defaultPrevented||e.button!==0||nativePresentation())return;
  clearTimeout(clickTimer);
  clickTimer=setTimeout(function(){{togglePlay();}},220);
}});
v.addEventListener('dblclick',function(){{clearTimeout(clickTimer);}});
v.addEventListener('play',function(){postState();});
v.addEventListener('loadedmetadata',function(){
  applyResume();
  syncFit();
  if(v.videoWidth>0&&v.videoHeight>0){ipc({type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0});}
  postState();
  if(false)v.play().catch(function(){});
},{once:true});
if(v.readyState>=1){
  applyResume();
  syncFit();
  if(v.videoWidth>0&&v.videoHeight>0){ipc({type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0});}
  postState();
}
if(false)v.play().catch(function(){});
v.addEventListener('pause',function(){sendProg(true);postState();});
v.addEventListener('timeupdate',function(){sendProg(false);});
v.addEventListener('seeked',function(){sendProg(true);});
v.addEventListener('volumechange',function(){savePrefs();});
v.addEventListener('ratechange',function(){savePrefs();});
v.addEventListener('ended',function(){lastSent=0;postState();postSec(0);ipc({type:'video-ended'});});
window.addEventListener('pagehide',function(){sendProg(true);});
window.addEventListener('beforeunload',function(){sendProg(true);});
ipc({type:'video-ready'});
})();
