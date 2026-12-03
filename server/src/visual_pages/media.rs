//! The built-in block's media guard: video and audio on a Live page or a Ghostex App start paused
//! and play only when the reader starts them.

/// Runs in the built-in block of a Live page and of an App (builtin.rs), so before any of the page's own scripts and before the
/// body is parsed. Three parts: an `autoplay` attribute (written in the HTML or set later by a
/// script) is taken off as soon as the element appears or gets it, and the element gets `controls`;
/// `HTMLMediaElement.prototype.play` refuses with `NotAllowedError`, like a browser's own autoplay
/// rule, unless the reader pressed that element or the call runs inside a reader's click, tap or
/// Enter/Space key; and a `play` event that neither explains is paused at once unless the page has
/// the reader's user activation (`navigator.userActivation.isActive`): the browser's own play
/// button starts playback without calling `play()` and without handing the page its pointer or
/// click events, so that activation is the only sign the reader pressed it, while the browser's own
/// autoplay racing the attribute's removal has none. An element the reader started once stays theirs, so its
/// controls, seeking, looping and the page's own play/pause buttons keep working. An element the
/// guard stopped gets `controls` while it is in the page, so the reader always has a play button.
///
/// CDXC:SessionChat 2026-12-03 DECISION:
/// User, about a Live page whose videos had `autoplay muted loop`: "i want videos to not auto play ever please because they would cause issues if they had audio. they need to be paused so i click to play them". User, asked whether Ghostex Apps get the same rule: "Yes, Apps too". So on every Live page and every Ghostex App video and audio start paused whatever the page's HTML or scripts say (`autoplay`, `.play()` on load, muted or not) and play only when the reader presses play. It is enforced in the block gxserver serves with every page and every App (`with_app_block`), so the desktop, a browser and the phone all get it, and pages and Apps made before this get it on their next open.
/// CDXC:SessionChat 2026-12-03 WHY:
/// Not done by stripping `autoplay` from the stored HTML on the server: a text rewrite cannot tell a tag from the same text inside a script or a code sample, and it would miss media that scripts create or start. Media inside a shadow root is still covered by the `play()` refusal but not by the `play` event check, which does not leave a shadow root; Web Audio (`AudioContext`) is not covered.
pub(super) const MEDIA_SCRIPT: &str = r##"<script>(function(){
var P=window.HTMLMediaElement&&HTMLMediaElement.prototype;if(!P||P.__gxHeld)return;
var play=P.play,mine=new WeakSet(),gesture=false,timer=0;
function media(n){return n instanceof HTMLMediaElement}
function hold(m){if(m.hasAttribute("autoplay"))m.removeAttribute("autoplay");if(m.isConnected&&!m.hasAttribute("controls"))m.controls=true}
function pressed(e){if(!e.isTrusted)return;var t=e.target;if(media(t))mine.add(t)}
function acting(e){if(!e.isTrusted)return;if(e.type==="keydown"&&e.key!=="Enter"&&e.key!==" ")return;pressed(e);gesture=true;clearTimeout(timer);timer=setTimeout(function(){gesture=false},0)}
["pointerdown","mousedown","touchstart"].forEach(function(t){window.addEventListener(t,pressed,true)});
["pointerup","click","keydown"].forEach(function(t){window.addEventListener(t,acting,true)});
P.play=function(){if(mine.has(this)||gesture){mine.add(this);return play.apply(this,arguments)}hold(this);return Promise.reject(new DOMException("Video and audio here play only when the reader presses play.","NotAllowedError"))};
Object.defineProperty(P,"__gxHeld",{value:true});
function activated(){var u=navigator.userActivation;return !u||u.isActive}
document.addEventListener("play",function(e){var m=e.target;if(!media(m)||mine.has(m))return;if(gesture||activated()){mine.add(m);return}m.pause();hold(m)},true);
function check(n){if(n.nodeType!==1)return;if(media(n)&&!mine.has(n)&&n.hasAttribute("autoplay"))hold(n);if(n.querySelectorAll)n.querySelectorAll("video[autoplay],audio[autoplay]").forEach(function(m){if(!mine.has(m))hold(m)})}
new MutationObserver(function(rs){rs.forEach(function(r){if(r.type==="attributes")check(r.target);else r.addedNodes.forEach(check)})}).observe(document.documentElement,{childList:true,subtree:true,attributes:true,attributeFilter:["autoplay"]});
})();</script>"##;
