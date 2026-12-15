function setup(root){
  /* A page that asks nothing and waits to be seen (SEEN_FOOTER below): the same footer with no questions, a reply box and Archive (switching live to Send to agent when the box has a reply). */
  var seen=root.hasAttribute("data-gx-seen");
  var used={},questions=[],options=[],exported=false,archiveState=null,sendState=null,archiveLabel=null,sendLabel=null;
  function hasReply(){return !!(seen&&notes&&notes.value.trim());}
  /* A draft restores only the questions it names (`partial`): one carried from an earlier version of the page (draft_carry.rs) holds just the reader's own answers, and the rest keep their Recommended picks. A saved draft names every question. */
  function collect(){var out={};questions.forEach(function(q){q.collect(out);});if(seen)out.seen=true;var t=notes&&notes.value.trim();if(t)out[notesKey]=t;return out;}
  function restore(answers,partial){questions.forEach(function(q){if(partial&&!(q.key in answers)&&!((q.key+" (note)") in answers))return;q.restore(answers);});if(notes&&(!partial||notesKey in answers))notes.value=typeof answers[notesKey]==="string"?answers[notesKey]:"";}
  function syncOptions(){options.forEach(function(o){o.sync();});emitPicks();}
  /* Before the reader touches anything: the picks the agent marked `picked`, else each question's recommended choices (one for pick one; none with `preselect="false"`), and each menu's `selected` option, so a page can be sent as it opens. */
  function prefill(){questions.forEach(function(q){q.prefill();});}
  function syncSeenButton(){
    if(!seen||exported||!archiveState||!sendState||button.disabled)return;
    var sending=hasReply(),mode=sending?"send":"archive",changed=button.getAttribute("data-gx-mode")!==mode;
    button.setAttribute("data-gx-mode",mode);
    archiveState.setAttribute("aria-hidden",sending?"true":"false");sendState.setAttribute("aria-hidden",sending?"false":"true");
    button.setAttribute("aria-label",sending?"Send to agent":"Seen");
    if(changed)syncSendTip();
  }
  function syncSendTip(){
    if(seen&&!exported&&!button.disabled){
      var sending=button.getAttribute("data-gx-mode")==="send";
      button.setAttribute("data-gx-tip",sending?"Send to agent":button.hasAttribute("data-gx-tip-more")?"Mark as seen":"Seen");
    }
    if(tipFor===button)showTip(button);
  }
  /* The reader's picks so far are kept on the host (PAGE_API's draft), so closing and reopening the page loses nothing. */
  var userTouched=false;
  function changed(){userTouched=true;hideSkipConfirm();syncOptions();syncSeenButton();if(typeof tallied==="function")tallied();if(window.ghostex&&ghostex.__saveDraft)ghostex.__saveDraft("kit",collect());}
  addRowChoices(root);
  var made=addCardChoices(root),orphans=[];
  questions=Array.prototype.map.call(root.querySelectorAll("gx-question"),function(qe,index){return question(qe,index,used,changed);});
  /* `ghostex.picks` (kit/example.js) reads these questions by name, title or tag. */
  PICKS.source={all:function(){return questions;},find:function(n){n=String(n).trim().toLowerCase();return questions.filter(function(q){return q.key.toLowerCase()===n||(!!q.tag&&q.tag.toLowerCase()===n)||(!!q.title&&q.title.toLowerCase()===n);})[0]||null;}};
  var explicit=bindOptions(questions,orphans),rowTies=bindRows(questions,changed),auto=autoTie(questions,explicit.concat(rowTies));
  var repeated=repeatedLists(questions,explicit.concat(rowTies,auto.options).map(function(o){return o.q;})),allRows=rowTies,lists=[];
  allRows.forEach(function(o){if(!lists.some(function(L){return L.q===o.q;}))lists.push(rowList(o.q,allRows.filter(function(x){return x.q===o.q;}),changed));});
  /* A row's note goes with its question's answer as "<key> · <value> (note)", the key the answers card already folds into the question's row (packages/gx-chat-core/src/transcript/page_answers.rs). */
  allRows.forEach(function(o){var q=o.q,k=q.key+" \u00b7 "+o.value+" (note)",c0=q.collect,r0=q.restore,l0=q.lock,lp0=q.lockPreview,u0=q.unlock;
    q.collect=function(out){c0(out);var t=o.note.value.trim();if(t)out[k]=t;};
    q.restore=function(a){r0(a);o.note.value=typeof a[k]==="string"?a[k]:"";};
    q.lock=function(keepEmpty){l0(keepEmpty);o.note.readOnly=true;};
    q.lockPreview=function(){lp0();o.note.readOnly=true;};
    q.unlock=function(){u0();o.note.readOnly=false;};});
  var cards=tidyCards(questions,explicit.concat(auto.options,rowTies));
  options=explicit.concat(auto.options,allRows,lists,cards);
  var empty=questions.filter(function(q){return q.isChoice&&!q.choices.length;}).map(function(q){return{question:q.key,tag:q.tag,title:q.title};});
  window.__ghostexKit={tied:explicit.length,auto:auto.report.auto,untied:auto.report.untied,rows:rowTies.length,repeated:repeated,made:made,empty:empty,orphans:orphans,loose:looseCards(root)};syncOptions();
  function refoldAll(){allRows.forEach(function(o){o.refold();});lists.forEach(function(L){L.sync();});}
  if(allRows.length){
    refoldAll();addEventListener("load",refoldAll);if(document.fonts&&document.fonts.ready)document.fonts.ready.then(refoldAll);
    var foldWidth=root.clientWidth;if(window.ResizeObserver)new ResizeObserver(function(){if(root.clientWidth!==foldWidth){foldWidth=root.clientWidth;refoldAll();}}).observe(root);
    /* The keys in a list: arrows or J and K move between rows and group headers, Space or X picks, O opens or folds a long row, N writes its note; / goes to the filter of the list on screen. */
    document.addEventListener("keydown",function(e){
      var t=e.target;if(!t||!t.classList||e.metaKey||e.ctrlKey||e.altKey||e.isComposing)return;
      if(e.key==="/"&&!t.closest("input,textarea,select,[contenteditable]")){var vis=lists.filter(function(L){var r=L.range();return L.filter&&r.bottom>0&&r.top<innerHeight;})[0];if(vis){e.preventDefault();vis.filter.focus();}return;}
      var L=t.__gxList;if(!L||!(t.classList.contains("gx-row")||t.classList.contains("gx-row-group")))return;
      var s=L.stops(),i=s.indexOf(t),k=e.key;
      function go(j){if(j<0||j>=s.length)return;s.forEach(function(x){x.tabIndex=-1;});s[j].tabIndex=0;s[j].focus();}
      if(k==="ArrowDown"||k==="j"||k==="J"){e.preventDefault();go(i+1);}
      else if(k==="ArrowUp"||k==="k"||k==="K"){e.preventDefault();go(i-1);}
      else if(k===" "||k==="x"||k==="X"){e.preventDefault();t.click();}
      else if((k==="o"||k==="O")&&t.__gxRow&&(t.__gxRow.long||t.__gxRow.open)){e.preventDefault();t.__gxRow.open=!t.__gxRow.open;t.__gxRow.refold();L.sync();}
      else if((k==="n"||k==="N")&&t.__gxRow){e.preventDefault();t.__gxRow.openNote();}
    });
  }
  /* An exported page's answers name each question as well as its key (theme.rs PAGE_API, exported.rs): its tag, its text, the value and label of what was picked, and its note. */
  window.__ghostexKit.describe=function(a){a=a||{};var rows=questions.map(function(q){var v=a[q.key],r={tag:q.tag||null,question:q.title,key:q.key,value:v===undefined?null:v};
    if(q.choices.length){var lab=function(x){var c=q.choices.filter(function(c){return c.value===x;})[0];return c?c.label:x;};r.label=Array.isArray(v)?v.map(lab):v==null||v===SKIPPED?null:lab(v);}
    var n=a[q.key+" (note)"];r.note=typeof n==="string"?n:null;return r;});
    if(notes&&typeof a[notesKey]==="string")rows.push({tag:null,question:seen?"Reply about this page":"Anything else?",key:notesKey,value:a[notesKey],note:null});return rows;};
  /* "Anything else?": see the SessionChat 2026-11-04 DECISION on KIT_SCRIPT. */
  var last=questions[questions.length-1],notes=null,notesCard=null,notesTitleEl=null,notesOrigTitle=seen?"Reply about this page":"Anything else?",notesKey=seen?"reply":NOTES;
  for(var copy=2;questions.some(function(q){return q.key===notesKey||q.key+" (note)"===notesKey;});copy++)notesKey=NOTES+" ("+copy+")";
  if(!(last&&!last.isChoice&&!last.choices.length&&OWN_NOTES.test(last.title))){
    notesCard=el("div","gx-notes");var notesHead=el("div","gx-q-head"),notesTitle=el("div","gx-q-title",notesOrigTitle);notesTitle.id="gx-notes-title";notesTitleEl=notesTitle;
    notes=el("textarea","gx-text");notes.setAttribute("aria-labelledby","gx-notes-title");notes.placeholder=seen?"Write a reply about the page, or paste images (optional)":"Write anything more, or paste images (optional)";notes.__gxThumbs=true;
    notes.addEventListener("input",changed);notesHead.append(notesTitle);notesCard.append(notesHead,notes);
  }
  var bar=el("div","gx-send"),button=el("button","gx-send-button"),label=el("span",null,root.getAttribute("submit")||"Send answers"),status=el("span","gx-send-status"),info=el("button","gx-send-info");
  /* The sentence about blank questions is an (i) icon with the quick tooltip, not a line of text beside the buttons (the SessionChat 2026-10-24 DECISION in apps/desktop/src/app/native_chat/ask_card.rs `ask_info_hint`). Any status message replaces the icon. */
  var infoText=seen?"Marks the page seen when blank, or sends your reply to the agent and marks it seen.":"Questions you leave blank are sent as skipped.";info.type="button";info.setAttribute("aria-label",infoText);info.setAttribute("data-gx-tip",infoText);info.innerHTML='<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 18 0a9 9 0 0 0 -18 0"/><path d="M12 9h.01"/><path d="M11 12h1v4h1"/></svg>';status.append(info);
  var mac=/Mac|iPhone|iPad/.test(navigator.platform||"");
  /* The shortcuts show in the kit's tooltip as key caps, the keys this platform uses, not on the buttons. */
  button.setAttribute("data-gx-tip",seen?"Seen":"Send answers");button.setAttribute("data-gx-tip-keys",mac?"⌘ Enter":"Ctrl Enter");
  /* Skip all: has no keyboard shortcut, asks before dropping any picks or typed text, and never clears picks, notes or typed text on the page (the draft keeps them until the user really sends). */
  var skipAll=el("button","gx-skip-all");skipAll.type="button";skipAll.append(el("span",null,"Skip all"));
  var skipConfirm=el("div","gx-skip-confirm"),skipMsg=el("span","gx-skip-confirm-msg"),skipActions=el("span","gx-skip-confirm-actions"),skipKeep=el("button","gx-skip-keep","Keep my picks"),skipGo=el("button","gx-skip-go","Skip all");
  skipConfirm.hidden=true;skipConfirm.setAttribute("role","alertdialog");skipConfirm.setAttribute("aria-live","polite");
  skipKeep.type="button";skipGo.type="button";skipActions.append(skipKeep,skipGo);skipConfirm.append(skipMsg,skipActions);
  function hideSkipConfirm(){if(skipConfirm)skipConfirm.hidden=true;}
  function skipPrompt(){
    var picked=questions.filter(function(q){return q.el.classList.contains("gx-has-answer");}).length;
    var extraNotes=!!(notes&&notes.value.trim())||allRows.some(function(o){return !!o.note.value.trim();});
    var typed=boxes().some(function(b){return !!b.value.trim();});
    if(picked>0&&extraNotes)return"Skip all and drop your "+picked+(picked===1?" pick":" picks")+" and notes?";
    if(picked>0)return"Skip all and drop your "+picked+(picked===1?" pick":" picks")+"?";
    if(typed)return"Skip all and drop what you typed?";
    return"";
  }
  function doSkipAll(){
    if(button.disabled)return;
    hideSkipConfirm();
    var out={};questions.forEach(function(q){out[q.key]=SKIPPED;});
    /* Never clear picks, notes or typed text on the page; the draft keeps them until the user really sends. */
    send(out);
  }
  button.type="button";if(seen){var archiveText=root.getAttribute("submit")||"Seen";button.classList.add("gx-send-seen");button.setAttribute("data-gx-mode","archive");button.setAttribute("aria-label",archiveText);archiveState=el("span","gx-btn-state gx-btn-archive");archiveState.insertAdjacentHTML("afterbegin",'<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m5 12 4 4L19 6"/></svg>');archiveLabel=el("span",null,archiveText);archiveState.append(archiveLabel);sendState=el("span","gx-btn-state gx-btn-send");sendLabel=el("span",null,"Send to agent");sendState.append(sendLabel);sendState.setAttribute("aria-hidden","true");button.append(archiveState,sendState);bar.append(status,button);}else{button.append(label);bar.append(status,skipAll,button);}if(notesCard)root.append(notesCard);if(!seen)root.append(skipConfirm);root.append(bar);
  skipAll.addEventListener("click",function(){
    if(button.disabled)return;
    var prompt=skipPrompt();
    if(!prompt){doSkipAll();return;}
    if(!skipConfirm.hidden){hideSkipConfirm();return;}
    skipMsg.textContent=prompt;skipConfirm.hidden=false;skipKeep.focus();
    if(skipConfirm.scrollIntoView)try{skipConfirm.scrollIntoView({block:"nearest",behavior:"smooth"});}catch(x){}
  });
  skipKeep.addEventListener("click",hideSkipConfirm);
  skipGo.addEventListener("click",doSkipAll);
  document.addEventListener("keydown",function(e){
    if(e.key==="Escape"&&!skipConfirm.hidden){e.preventDefault();e.stopPropagation();hideSkipConfirm();skipAll.focus();}
  },true);
  var dictStop=null;
  function lock(){if(dictStop)dictStop();hideSkipConfirm();questions.forEach(function(q){q.lock();});var replied=hasReply();if(notes){notes.readOnly=true;notesCard.hidden=!notes.value.trim();}syncOptions();allPills();button.disabled=true;skipAll.remove();skipConfirm.remove();if(seen&&archiveState&&sendState){button.setAttribute("data-gx-mode",replied?"send":"archive");archiveState.setAttribute("aria-hidden",replied?"true":"false");sendState.setAttribute("aria-hidden",replied?"false":"true");archiveLabel.textContent="Seen";sendLabel.textContent="Sent";button.setAttribute("aria-label",replied?"Sent":"Seen");}else{label.textContent=seen?"Seen":"Sent";}button.removeAttribute("data-gx-tip");button.removeAttribute("data-gx-tip-keys");status.classList.remove("gx-error");status.textContent=seen?(replied?"Sent to the agent and marked seen.":"Marked seen."):"Sent to the agent.";}
  function reviewOnly(){
    questions.forEach(function(q){q.lock(true);});
    if(notes)notes.readOnly=true;
    syncOptions();allPills();
    button.disabled=skipAll.disabled=true;
    info.remove();
    root.querySelectorAll(".gx-send-button,.gx-skip-all").forEach(function(b){b.removeAttribute("data-gx-tip");});
    document.querySelectorAll(".gx-rowbar .gx-send-button").forEach(function(b){b.disabled=true;});
  }
  function showDelivery(){
    var failure=ghostex.deliveryFailure&&ghostex.deliveryFailure("owner");
    if(!failure){if(ghostex.deliveryPending)status.textContent="Your answers are saved and on their way.";return;}
    status.classList.add("gx-error");status.textContent=failure+" Your answers are saved.";
    var retryLabel=seen&&sendState?sendLabel:label;
    if(seen&&sendState){
      button.setAttribute("data-gx-mode","send");
      archiveState.setAttribute("aria-hidden","true");sendState.setAttribute("aria-hidden","false");
    }
    retryLabel.textContent="Send again";button.setAttribute("aria-label","Send again");button.disabled=false;
    button.onclick=function(){
      button.disabled=true;
      ghostex.retryDelivery("owner").then(function(){
        button.onclick=null;lock();status.textContent="Your answers are saved and on their way.";
      },function(error){button.disabled=false;status.textContent=error.message;});
    };
  }
  /* CDXC:SessionChat 2026-11-11 DECISION:
     User: "please show number of questions answered so far in bottom right corner always". A page with questions shows "3 of 10 answered" in a small glass pill fixed at the window's bottom right, whatever the scroll, updated as the reader answers. A question counts as answered as the tile's check and Send count it (`gx-has-answer`): a choice picked, or a note or text written; one left blank counts as not answered, also after Skip all. All answered turns it green. (2026-11-12: it stays fully on screen: User, on an Android phone's page sheet where the pill's right end was cut off by the screen's edge: "make questions bottom right not off screen pls". Its margin is the page's own gutter (16px on a phone, 24px otherwise) or the safe area, it shrinks with an ellipsis if the screen is narrower than its text, and the script places it by the visual viewport, so a web view whose layout is wider than the screen cannot push it off.) The page gets room at its end (the gutter plus 34px; measured from the pill since 2026-11-15, below), so scrolled to the bottom the pill sits below the send bar instead of on it. The floating window, a browser tab and the phone's page sheet all get it from here.
     CDXC:SessionChat 2026-11-15 DECISION: User, with a screenshot of a page on their Android foldable where the "1 of 2 answered" pill sat over an option card, among cards that overflowed and overlapped: "Please also make sure inline htmls don't look like this where stuff is over flowing and overlapping." Asked whether the pill should fade whenever content is under it or always show, the user answered "Always show", so the "always" above stands: the pill never hides. It cannot hide a control: clicks and taps go through it (`pointer-events:none`), and the page's room at its end is measured from the pill itself (its margin, its height at the current text size and a 12px gap), so scrolled to the end every card, the send bar and its buttons sit clear above it. Supersedes the fading pill tried the same day. */
  var ownerTally=null,ownerRowbar=null;
  if(questions.length&&!seen){
    var tally=el("div","gx-tally");tally.setAttribute("role","status");tally.setAttribute("aria-live","polite");
    /* While a list's rows are on screen, a bar takes the pill's place: that list's picks, the page's count and Send (the SessionChat 2026-11-20 DECISION on `bindRows`). `ghostex visual check` treats it as it does the pill. */
    var rowbar=null,barNow=null,barAll=null;
    if(lists.length){rowbar=el("div","gx-rowbar");rowbar.setAttribute("role","region");rowbar.setAttribute("aria-label","Picks");barNow=el("span","gx-rowbar-now");barAll=el("span","gx-rowbar-all");
      var barSend=el("button","gx-send-button");barSend.type="button";barSend.append(el("span",null,root.getAttribute("submit")||"Send answers"));barSend.addEventListener("click",pressSend);rowbar.append(barNow,barAll,barSend);}
    var barSync=function(){if(!rowbar)return;var vh=innerHeight,best=null,most=0;
      if(!button.disabled)lists.forEach(function(L){var r=L.range();if(!isFinite(r.top))return;var vis=Math.min(r.bottom,vh*0.85)-Math.max(r.top,vh*0.15);if(vis>most){most=vis;best=L;}});
      if(!best&&tipFor===barSend)hideTip();
      rowbar.classList.toggle("gx-on",!!best);tally.classList.toggle("gx-tally-off",!!best);
      if(best){var n=questions.filter(function(q){return q.el.classList.contains("gx-has-answer");}).length;barNow.innerHTML=(best.q.tag?'<span class="gx-rowbar-tag">'+esc(best.q.tag)+"</span>":"")+best.now();barAll.textContent=countText(n);}};
    var barQueued=false,barLater=function(){if(barQueued)return;barQueued=true;requestAnimationFrame(function(){barQueued=false;barSync();});};
    /* CDXC:SessionChat 2026-12-15 DECISION: from the approved "Live pages: the final result" page (Q1610): until the reader changes anything, the answers on the page are only the agent's suggestions, so the count reads "3 suggested" (or "2 of 3 suggested") instead of "3 of 3 answered", and turns green only once the reader has answered. */
    var countText=function(n){var N=questions.length;if(userTouched||n===0)return n+" of "+N+" answered";return n===N?n+" suggested":n+" of "+N+" suggested";};
    var tallied=function(){var n=questions.filter(function(q){return q.el.classList.contains("gx-has-answer");}).length,text=countText(n);if(tally.textContent!==text){tally.textContent=text;place();}tally.classList.toggle("gx-all",userTouched&&n===questions.length);barLater();};
    /* The pill must sit fully on the screen the reader sees. A fixed box is placed against the layout viewport, which a phone's web view (overview mode, a wider layout than the screen, a pinch zoom) can make wider than the screen, so the stylesheet's offsets are only a first guess: this measures where the pill landed against the visual viewport and moves it by the difference, with the same margin from the right and bottom edges as the stylesheet gives. */
    var place=function(){
      var vv=window.visualViewport,de=document.documentElement;
      tally.style.right=tally.style.bottom="";
      var cs=getComputedStyle(tally),gr=parseFloat(cs.right)||16,gb=parseFloat(cs.bottom)||16,r=tally.getBoundingClientRect();
      var dx=(vv?vv.offsetLeft+vv.width:de.clientWidth)-gr-r.right,dy=(vv?vv.offsetTop+vv.height:innerHeight)-gb-r.bottom;
      if(Math.abs(dx)>0.5)tally.style.right=(gr-dx)+"px";
      if(Math.abs(dy)>0.5)tally.style.bottom=(gb-dy)+"px";
      /* The room at the page's end is the pill's own height plus its margin and a gap, measured, so a larger text size (Android's font size setting) or a wider gutter still leaves the last content clear of it. */
      if(rowbar)rowbar.style.bottom=tally.style.bottom;
      room.style.height=Math.ceil(gb+Math.max(tally.getBoundingClientRect().height,rowbar?rowbar.offsetHeight:0)+ROOM_GAP)+"px";
    };
    var room=el("div","gx-tally-room"),ROOM_GAP=12;
    document.body.append(room,tally);if(rowbar){document.body.append(rowbar);addEventListener("scroll",barLater,{passive:true});addEventListener("resize",barLater);}ownerTally=tally;ownerRowbar=rowbar;tallied();place();
    window.addEventListener("resize",place);
    window.addEventListener("load",place);
    if(window.visualViewport){visualViewport.addEventListener("resize",place);visualViewport.addEventListener("scroll",place);}
    new MutationObserver(tallied).observe(root,{subtree:true,attributes:true,attributeFilter:["class"]});
  }
  /* The boxes the reader types in, drawn over the kit's textareas (richBox). */
  boxes().forEach(richBox);
  function boxes(){return Array.prototype.slice.call(root.querySelectorAll("textarea.gx-note,textarea.gx-text"));}
  function edited(area){fire(area);}
  /* Redraws a box from its text (unless the box itself just wrote it), and the "Anything else?" box's thumbnails under it. */
  function pills(area){
    if(area.__gxBox){if(area.__gxQuiet)boxState(area);else renderBox(area);}
    if(!area.__gxThumbs)return;
    var row=area.__gxPills;if(!row){row=el("div","gx-pills gx-thumbs");(area.__gxBox||area).after(row);area.__gxPills=row;}
    var found=imageRefs(area.value),sig=found.map(function(r){return r.start+":"+r.source;}).join("\n")+(area.readOnly?"|locked":"");
    if(row.__gxSig!==sig){row.__gxSig=sig;row.textContent="";
      found.forEach(function(r){
        var thumb=el("span","gx-thumb"),img=el("img");img.alt=r.label;thumb.setAttribute("data-path",r.path);thumb.setAttribute("data-gx-tip",r.label+": "+r.path);
        function put(src){img.src=src;thumb.prepend(img);}
        if(shown[r.path])put(shown[r.path]);else imageFor(r.path).then(put,function(){thumb.remove();row.hidden=!row.querySelector(".gx-thumb")||area.hidden;});
        if(!area.readOnly){var x=el("button","gx-pill-x","\u00d7");x.type="button";x.setAttribute("aria-label","Remove "+r.label);x.addEventListener("click",function(){var v=area.value,s=r.start,e=r.end;if(v.slice(s,e)!==r.source)return;if(s>0&&v.charAt(s-1)===" ")s--;else if(v.charAt(e)===" ")e++;area.value=v.slice(0,s)+v.slice(e);edited(area);});thumb.append(x);}
        row.append(thumb);
      });}
    row.hidden=!row.querySelector(".gx-thumb")||area.hidden;
  }
  function allPills(){boxes().forEach(pills);}
  var previewState=null,outsideBar=null,outsideBanner=null;
  var USER_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/></svg>';
  var BACK_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>';
  function setupOutsideAnswers(){
    if(!window.ghostex||ghostex.shared||ghostex.exported||outsideBar)return;
    var raw=Array.isArray(ghostex.outsideAnswers)?ghostex.outsideAnswers:[];
    if(!raw.length)return;
    /* Keep the latest submission per outside answerer, newest first. */
    var byName={},list=[];
    for(var i=raw.length-1;i>=0;i--){
      var item=raw[i];if(!item||typeof item!=="object")continue;
      var who=String(item.by||"Visitor").trim()||"Visitor";
      var key=who.toLowerCase();
      if(byName[key])continue;
      byName[key]=true;
      list.push({by:who,deliveryId:item.deliveryId,answeredAt:item.answeredAt||"",answers:item.answers&&typeof item.answers==="object"?item.answers:{}});
    }
    if(!list.length)return;
    outsideBar=el("div","gx-outside-bar");
    outsideBar.setAttribute("role","region");
    outsideBar.setAttribute("aria-label","Shared link answers");
    function renderBar(){
      outsideBar.textContent="";
      if(previewState){
        var viewing=el("span","gx-outside-viewing");
        viewing.innerHTML=USER_ICON;
        viewing.append(el("span",null,previewState.entry.by+"'s answers"));
        var back=el("button","gx-outside-back");
        back.type="button";
        back.innerHTML=BACK_ICON;
        back.append(el("span",null,"Back"));
        back.setAttribute("data-gx-tip","Back to your page");
        back.addEventListener("click",exitPreview);
        outsideBar.append(viewing,back);
      }else{
        list.forEach(function(entry){
          var chip=el("button","gx-outside-chip");
          chip.type="button";
          chip.setAttribute("data-gx-tip","Preview "+entry.by+"'s answers");
          chip.append(el("span","gx-outside-dot"),el("span",null,entry.by));
          chip.addEventListener("click",function(){enterPreview(entry);});
          outsideBar.append(chip);
        });
      }
    }
    function setPreviewHidden(node,hide){
      if(!node)return;
      if(hide)node.setAttribute("data-gx-preview-hidden","1");
      else node.removeAttribute("data-gx-preview-hidden");
    }
    function enterPreview(entry){
      if(dictStop)dictStop();
      if(!previewState){
        previewState={
          ownerAnswered:!!ghostex.answered,
          ownerAnswers:ghostex.answered?(ghostex.answers||{}):collect(),
          entry:entry
        };
      }else{
        previewState.entry=entry;
      }
      if(ghostex.__setPreview)ghostex.__setPreview(true);
      restore(entry.answers||{});
      questions.forEach(function(q){q.lockPreview();});
      if(notes){
        notes.readOnly=true;
        if(notesTitleEl)notesTitleEl.textContent=entry.by+"'s note";
        if(notesCard)notesCard.hidden=!notes.value.trim();
      }
      hideSkipConfirm();
      setPreviewHidden(bar,true);
      setPreviewHidden(ownerTally,true);
      setPreviewHidden(ownerRowbar,true);
      setPreviewHidden(document.getElementById("gx-answered"),true);
      if(!outsideBanner){
        outsideBanner=el("div","gx-outside-banner");
        outsideBanner.setAttribute("role","status");
      }
      var when="";
      try{when=entry.answeredAt?" on "+new Date(entry.answeredAt).toLocaleString():"";}catch(e){}
      outsideBanner.innerHTML=USER_ICON;
      outsideBanner.append(el("span",null,"Viewing "+entry.by+"'s answers (read-only) \u00b7 submitted via share link"+when+". Press Back to return to your page."));
      var failure=entry.deliveryId&&ghostex.deliveryFailure&&ghostex.deliveryFailure(entry.deliveryId);
      if(failure){
        var reason=el("span",null,failure+" The answers are saved.");
        var again=el("button","gx-outside-back","Send again");again.type="button";
        again.addEventListener("click",function(){
          again.disabled=true;
          ghostex.retryDelivery(entry.deliveryId).then(function(){
            reason.textContent="The saved answers are on their way.";again.remove();
          },function(error){again.disabled=false;reason.textContent=error.message;});
        });
        outsideBanner.append(reason,again);
      }
      if(!outsideBanner.isConnected){
        var firstQ=root.querySelector("gx-question");
        if(firstQ&&firstQ.parentNode)firstQ.parentNode.insertBefore(outsideBanner,firstQ);
        else root.insertBefore(outsideBanner,root.firstChild);
      }
      syncOptions();
      allPills();
      renderBar();
    }
    function exitPreview(){
      if(!previewState)return;
      var snap=previewState;
      previewState=null;
      if(outsideBanner&&outsideBanner.isConnected)outsideBanner.remove();
      if(notesTitleEl)notesTitleEl.textContent=notesOrigTitle;
      setPreviewHidden(bar,false);
      setPreviewHidden(ownerTally,false);
      setPreviewHidden(ownerRowbar,false);
      setPreviewHidden(document.getElementById("gx-answered"),false);
      if(snap.ownerAnswered){
        questions.forEach(function(q){q.unlock();});
        restore(snap.ownerAnswers||{});
        lock();showDelivery();
      }else{
        questions.forEach(function(q){q.unlock();});
        if(notes){notes.readOnly=false;if(notesCard)notesCard.hidden=false;}
        restore(snap.ownerAnswers||{});
        if(window.__gxReadOnly)reviewOnly();
        else{syncOptions();allPills();syncSeenButton();}
      }
      if(ghostex.__setPreview)ghostex.__setPreview(false);
      renderBar();
    }
    renderBar();
    document.body.insertBefore(outsideBar,document.body.firstChild);
    window.__ghostexPreviewOutside=function(name){
      if(!name){exitPreview();return;}
      var target=list.filter(function(x){return x.by.toLowerCase()===String(name).trim().toLowerCase();})[0]||list[0];
      if(target)enterPreview(target);
    };
  }
  if(!window.ghostex){button.disabled=true;skipAll.remove();skipConfirm.remove();status.textContent="This Ghostex can't send answers from a page; type them in the chat.";return;}
  if(ghostex.answered){restore(ghostex.answers||{});lock();showDelivery();setupOutsideAnswers();return;}
  document.addEventListener("gx-answers-restored",function(){restore(ghostex.answers||{});lock();showDelivery();});
  /* An exported page has no Ghostex to send to: Send becomes Export answers, which shows the answers to copy or download, and the page stays open for more (exported.rs). */
  exported=!!ghostex.exported;
  if(exported){if(seen){button.classList.remove("gx-send-seen");button.removeAttribute("data-gx-mode");button.removeAttribute("aria-label");archiveState=sendState=null;button.textContent="";button.append(label);}else{var svg=button.querySelector("svg");if(svg)svg.remove();}label.textContent="Export answers";button.setAttribute("data-gx-tip","Export answers");skipAll.remove();skipConfirm.remove();infoText=seen?"Exports that you saw the page, with your reply if you write one.":"Questions you leave blank are exported as skipped.";info.setAttribute("aria-label",infoText);info.setAttribute("data-gx-tip",infoText);}
  prefill();var prefillJson=JSON.stringify(collect());
  var saved=ghostex.__draft&&ghostex.__draft("kit");if(saved&&typeof saved==="object"){restore(saved,true);if(JSON.stringify(collect())!==prefillJson)userTouched=true;}syncOptions();
  syncSeenButton();
  /* Pasted images: see the Clipboard DECISIONs on KIT_SCRIPT. */
  var pendingImages=0,kept={},keptSize=0,savedThumbs=ghostex.__draft&&ghostex.__draft("thumbs");
  function keepSmall(k,d){if(typeof d==="string"&&/^data:image\//.test(d)&&!kept[k]){small[k]=kept[k]=d;keptSize+=d.length;}}
  if(savedThumbs&&typeof savedThumbs==="object")Object.keys(savedThumbs).forEach(function(k){keepSmall(k,savedThumbs[k]);});
  if(window.__gxReadOnly){reviewOnly();setupOutsideAnswers();return;}
  /* A small JPEG of the pasted image for the draft, so a reopened page still shows its thumbnail. */
  function shrink(file){return new Promise(function(resolve){var url=URL.createObjectURL(file),img=new Image();
    img.onload=function(){var k=Math.min(1,112/Math.max(img.naturalWidth,img.naturalHeight,1)),c=document.createElement("canvas");c.width=Math.max(1,Math.round(img.naturalWidth*k));c.height=Math.max(1,Math.round(img.naturalHeight*k));var g=c.getContext("2d");g.fillStyle="rgb(128,128,128)";g.fillRect(0,0,c.width,c.height);g.drawImage(img,0,0,c.width,c.height);URL.revokeObjectURL(url);try{resolve(c.toDataURL("image/jpeg",0.7));}catch(x){resolve(null);}};
    img.onerror=function(){URL.revokeObjectURL(url);resolve(null);};img.src=url;});}
  function keepThumb(path,file){shrink(file).then(function(d){if(!d||keptSize+d.length>24000||button.disabled)return;kept[path]=small[path]=d;keptSize+=d.length;if(ghostex.__saveDraft)ghostex.__saveDraft("thumbs",kept);});}
  function nextImage(){var top=0;boxes().forEach(function(t){t.value.replace(/\[Image #(\d+)\]\(/g,function(_,n){top=Math.max(top,+n);});});return top+1;}
  function hint(area,text,error){var h=area.__gxHint;if(!h){h=el("div","gx-paste");(area.__gxPills||area.__gxBox||area).after(h);area.__gxHint=h;}h.textContent=text||"";h.classList.toggle("gx-error",!!error);h.hidden=!text;}
  function upload(file){if(exported)return Promise.reject(new Error("Pictures can't be added to an exported page. Describe them in words instead."));return fetch(base+"/image",{method:"POST",body:new Blob([file])}).then(function(r){return r.json().catch(function(){return{};}).then(function(j){if(r.ok&&j.ok&&j.path)return j.path;throw new Error(j.error||"The pasted image could not be saved.");});});}
  root.addEventListener("input",function(e){if(e.target&&e.target.matches&&e.target.matches("textarea.gx-note,textarea.gx-text"))pills(e.target);},true);
  root.addEventListener("paste",function(e){
    var t=e.target,ed=t&&t.closest&&t.closest(".gx-box"),area=ed?ed.__gxArea:t&&t.matches&&t.matches("textarea.gx-note,textarea.gx-text")?t:null;
    if(!area||area.readOnly||button.disabled)return;
    var files=[];Array.prototype.forEach.call(e.clipboardData&&e.clipboardData.items||[],function(i){if(i.kind==="file"&&/^image\//.test(i.type)){var f=i.getAsFile();if(f)files.push(f);}});
    if(!files.length)return;
    e.preventDefault();
    var at=ed&&caretIn(ed),original=area.value,start=at?at.start:ed?original.length:area.selectionStart,end=at?at.end:ed?original.length:area.selectionEnd,paths=[];
    pendingImages++;hint(area,files.length>1?"Saving the pasted images…":"Saving the pasted image…");
    files.reduce(function(chain,f){return chain.then(function(){return upload(f).then(function(p){paths.push(p);knownImage(p,f);if(area.__gxThumbs)keepThumb(p,f);});});},Promise.resolve()).then(function(){hint(area,"");},function(error){hint(area,error&&error.message||"The pasted image could not be saved.",true);}).then(function(){
      pendingImages--;if(!paths.length)return;
      /* Typing went on while it saved: the selection taken at the paste no longer fits, so the references go at the end. */
      var v=area.value,s=v===original?start:v.length,en=v===original?end:s;
      paths.forEach(function(p){var ref="[Image #"+nextImage()+"]("+p+")",lead=s>0&&!/\s/.test(v.charAt(s-1))?" ":"",ins=lead+ref+" ";v=v.slice(0,s)+ins+v.slice(en);s=en=s+ins.length;area.value=v;});
      edited(area);
      if(area.__gxBox&&document.activeElement===area.__gxBox)setCaret(area.__gxBox,s);else if(document.activeElement===area)area.setSelectionRange(s,s);
    });
  },true);
  /* Dictate: see the CDXC:Dictate 2026-11-16 DECISION in apps/desktop/src/app/window/visual_page_modal/page_dictation.rs. Where the page's host can dictate (`__ghostexHostDictate`: the floating page window) each box gets a microphone; the host records and transcribes, and the words go in at the caret (or over the selection) the box had when the recording started while its text is unchanged, at its end otherwise. */
  var dictateHost=typeof window.__ghostexHostDictate==="function"?window.__ghostexHostDictate:null;
  if(dictateHost){
    var MIC_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 5a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0z"/><path d="M5 10a7 7 0 0 0 14 0"/><path d="M8 21h8"/><path d="M12 17v4"/></svg>',
      STOP_ICON='<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="2" fill="currentColor"/></svg>',
      SPIN_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"/></svg>';
    var dictPhase="idle",dictTarget=null,keyboard=!window.matchMedia||matchMedia("(pointer:fine)").matches;
    dictStop=function(){if(dictPhase!=="idle")dictateHost("cancel");};
    /* Only a changed icon is redrawn, and the icon takes no pointer: a new icon under a press loses its click (CDXC:Dictate 2026-11-21 WHY in apps/desktop/src/app/page_dictation.rs). */
    var micLook=function(){boxes().forEach(function(a){var m=a.__gxMic;if(!m)return;
      var mine=!!dictTarget&&dictTarget.area===a,rec=mine&&(dictPhase==="recording"||dictPhase==="starting"),busy=mine&&dictPhase==="transcribing",tip=rec?"Stop and transcribe":busy?"Transcribing…":"Dictate";
      m.classList.toggle("gx-mic-on",rec);m.classList.toggle("gx-mic-busy",busy);var icon=rec?STOP_ICON:busy?SPIN_ICON:MIC_ICON;if(m.__gxIcon!==icon){m.innerHTML=icon;m.__gxIcon=icon;}
      m.setAttribute("aria-label",tip);m.setAttribute("data-gx-tip",tip);m.setAttribute("aria-pressed",rec?"true":"false");m.disabled=button.disabled||(dictPhase!=="idle"&&!mine);});};
    var dictHint=function(a,text,error){hint(a,text,error);a.__gxDictHint=!!text&&!error;};
    boxes().forEach(function(area){
      var ed=area.__gxBox;if(!ed||area.__gxMic)return;
      var field=el("div","gx-field"),m=el("button","gx-mic");area.before(field);field.append(area,ed,m);m.type="button";area.__gxMic=m;
      /* The press leaves the keyboard and the caret in the box, which shows where the words will land. */
      m.addEventListener("mousedown",function(e){e.preventDefault();});
      m.addEventListener("click",function(){
        if(area.readOnly||button.disabled)return;
        if(dictPhase==="idle"){if(document.activeElement!==ed)area.focus();var c=caretIn(ed),v=area.value;dictTarget={area:area,value:v,start:c?c.start:v.length,end:c?c.end:v.length};boxes().forEach(function(b){if(b.__gxDictHint)dictHint(b,"");});}
        else if(!dictTarget||dictTarget.area!==area||dictPhase==="transcribing")return;
        dictateHost("toggle");
      });
      boxState(area);
    });
    micLook();
    /* Escape cancels a recording or a transcription (the recording is kept on the computer). */
    root.addEventListener("keydown",function(e){if(e.key==="Escape"&&dictPhase!=="idle"){e.preventDefault();e.stopPropagation();dictateHost("cancel");}},true);
    window.addEventListener("gx-dictation",function(e){
      var d=e.detail||{},t=dictTarget,a=t&&t.area;
      if(typeof d.phase==="string"){dictPhase=d.phase;
        if(a){if(d.phase==="starting")dictHint(a,"Starting the microphone…");else if(d.phase==="recording")dictHint(a,keyboard?"Listening… press the microphone again to transcribe, or Escape to cancel.":"Listening… tap the microphone again to transcribe.");else if(d.phase==="transcribing")dictHint(a,"Transcribing…");
          /* A cancel kept the recording (`restorable`, CDXC:Dictate 2026-11-21 in apps/desktop/src/app/voice_agent/dictation.rs): say so, with Restore, which types it into this box. */
          else if(d.restorable&&!a.readOnly&&!button.disabled){dictHint(a,"Dictation cancelled. Your recording is kept.");var r=el("button","gx-dict-restore","Restore");r.type="button";r.setAttribute("data-gx-tip","Transcribe the cancelled recording into this box");r.addEventListener("mousedown",function(e){e.preventDefault();});r.addEventListener("click",function(){dictateHost("restore");});a.__gxHint.append(r);}
          else if(a.__gxDictHint)dictHint(a,"");}}
      if(typeof d.text==="string"&&d.text.trim()&&a){
        if(a.readOnly||button.disabled)dictHint(a,"Your answers were already sent, so the dictated words were not added.",true);
        else{var v=a.value,s,en;if(v===t.value){s=t.start;en=t.end;}else{var c=a.__gxBox&&document.activeElement===a.__gxBox?caretIn(a.__gxBox):null;s=c?c.start:v.length;en=c?c.end:v.length;}
          var lead=s>0&&!/\s/.test(v.charAt(s-1))?" ":"",tail=en<v.length&&!/\s/.test(v.charAt(en))?" ":"",ins=lead+d.text.trim()+tail;
          a.value=v.slice(0,s)+ins+v.slice(en);edited(a);s+=ins.length;if(a.__gxBox&&document.activeElement===a.__gxBox)setCaret(a.__gxBox,s);t.value=a.value;t.start=t.end=s;}}
      if(d.error&&a)dictHint(a,d.message||d.error,true);
      micLook();
    });
  }
  allPills();
  setupOutsideAnswers();
  /* A newer draft than the one the page was served came after it loaded (PAGE_API's "gx-draft", sent only before the reader changed anything): show it. */
  document.addEventListener("gx-draft",function(){if(button.disabled||previewState)return;var s=ghostex.__draft("kit"),t=ghostex.__draft("thumbs");boxes().forEach(function(b){b.value="";});if(s&&typeof s==="object"){restore(s,true);if(JSON.stringify(collect())!==prefillJson)userTouched=true;}else{restore({});prefill();}if(t&&typeof t==="object")Object.keys(t).forEach(function(k){keepSmall(k,t[k]);});syncOptions();allPills();syncSeenButton();});
  function send(out,sent){
    if(ghostex.answered||button.disabled)return;
    if(pendingImages){status.classList.add("gx-error");status.textContent="Wait for the pasted image to finish saving.";return;}
    if(exported){status.classList.remove("gx-error");ghostex.submit(out).then(function(){status.textContent="Answers exported. Send them back to whoever shared this page.";});return;}
    var sendingReply=hasReply();
    button.disabled=true;status.classList.remove("gx-error");status.textContent=seen&&!sendingReply?"Archiving\u2026":"Sending\u2026";
    /* A send that can't reach Ghostex keeps trying with everything left as typed, and says so (PAGE_API's submit). */
    ghostex.submit(out,function(message){status.classList.add("gx-error");status.textContent=message;}).then(function(){if(sent)sent();lock();showDelivery();},function(error){button.disabled=false;syncSeenButton();status.classList.add("gx-error");status.textContent=error&&error.message||"Your answers were not sent.";});
  }
  /* CDXC:SessionChat 2026-12-13 DECISION: "i dont like needing to hit send twice when i keep the default answers selected ... I wanna hit the send just once pls." One press of Send (or Cmd/Ctrl+Enter) sends, Recommended picks included: the press is the user's own action. Supersedes the 2026-12-12 confirmation tooltip that asked for a second press. Untouched picks still never send on their own (retire.rs, draft_carry.rs). */
  /* A declaration, not a function expression: the pick-rows bar above wires it before this line runs, and a handler name it can't find throws and stops setup with Send left unwired. */
  function pressSend(){if(!button.disabled)send(collect());}
  button.addEventListener("click",pressSend);
  document.addEventListener("keydown",function(e){
    if(e.key!=="Enter"||e.isComposing||button.disabled)return;
    if((e.ctrlKey||e.metaKey)&&!e.shiftKey&&!e.altKey){e.preventDefault();if(!e.repeat)send(collect());}
  });
  /* The app's question keys (issue #1069, CDXC:Hotkeys 2026-12-03 DECISION in packages/settings-catalog/src/hotkey_definitions.rs): the page's window catches them before the page and calls `step` with next, back, up, down, pick or note. Next walks the questions, then "Anything else?", then Send; Back walks back; Up and Down move between the focused question's answers; Pick picks (or ticks, on a pick-any question) the answer in focus, types in a text question, and on Send sends; Note puts the keyboard in the focused question's note box (or "Anything else?"). The focused question and answer wear an outline that moves, never a fill. `stepKeys` gets the keys' labels for the Send button's tooltip. */
  var stepAt=-1,stepAnswer=-1;
  function stepSlots(){var s=questions.filter(function(q){return !q.el.hidden;}).map(function(q){return{q:q,el:q.el};});if(notesCard&&notes&&!notes.hidden)s.push({notes:true,el:notesCard});s.push({send:true,el:button});return s;}
  function stepPaint(scroll){
    Array.prototype.forEach.call(document.querySelectorAll(".gx-step-on,.gx-step-answer"),function(n){n.classList.remove("gx-step-on","gx-step-answer");});
    var slot=stepSlots()[stepAt];if(!slot)return;slot.el.classList.add("gx-step-on");
    var c=slot.q&&slot.q.choices[stepAnswer];if(c)c.button.classList.add("gx-step-answer");
    if(scroll)(c&&c.button.offsetParent?c.button:slot.el).scrollIntoView({block:"nearest",behavior:"smooth"});
  }
  function stepEnter(){var slot=stepSlots()[stepAt],cs=slot&&slot.q?slot.q.choices:[];stepAnswer=-1;for(var i=0;i<cs.length;i++)if(cs[i].on()){stepAnswer=i;break;}if(stepAnswer<0&&cs.length)stepAnswer=0;}
  function stepBox(slot){var area=slot.q?slot.q.el.querySelector("textarea.gx-note,textarea.gx-text"):notes;if(!area||area.readOnly||area.hidden)return false;(area.__gxBox||area).focus();return true;}
  window.__ghostexKit.step=function(kind){
    if(button.disabled||previewState)return false;
    var slots=stepSlots(),a=document.activeElement;
    if(stepAt<0||stepAt>=slots.length){stepAt=0;stepEnter();if(kind==="next"||kind==="back"){stepPaint(true);return true;}}
    var slot=slots[stepAt],cs=slot.q?slot.q.choices:[];
    if(kind==="next"||kind==="back"){var to=Math.max(0,Math.min(slots.length-1,stepAt+(kind==="next"?1:-1)));if(to!==stepAt){stepAt=to;stepEnter();}if(a&&a!==document.body&&a.blur)a.blur();}
    else if(kind==="up"||kind==="down"){if(cs.length)stepAnswer=Math.max(0,Math.min(cs.length-1,stepAnswer+(kind==="down"?1:-1)));}
    else if(kind==="pick"){
      if(slot.send){button.click();return true;}
      var c=cs[stepAnswer];
      if(c){if(!c.button.disabled&&(slot.q.multiple||!c.on()))c.button.click();}else stepBox(slot);
    }
    else if(kind==="note")stepBox(slot.send&&notes?{notes:true}:slot);
    stepPaint(true);return true;
  };
  window.__ghostexKit.stepKeys=function(keys){
    var pick=(keys&&keys.pick||"").trim();
    if(pick){button.setAttribute("data-gx-tip-more","Pick");button.setAttribute("data-gx-tip-more-keys",pick);}
    else{button.removeAttribute("data-gx-tip-more");button.removeAttribute("data-gx-tip-more-keys");}
    syncSendTip();
  };
}
