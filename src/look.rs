//! How the pages the server writes look: the colours of the desktop program, and on the sign-in page a
//! drawing of the kind one makes with it (an excavation plan: contours, units, section line, scale).

pub(crate) const STYLE: &str = "
:root{--window:#f3f4f6;--panel:#fff;--border:#d8dce2;--text:#1f2933;--dim:#5b6472;--accent:#1d63c4;--on:#fff;--hover:#e8f0fe}
@media (prefers-color-scheme:dark){:root{--window:#1e2227;--panel:#262b31;--border:#3a4048;--text:#e5e7eb;--dim:#9aa3ad;
--accent:#4ea1ff;--on:#0b1b2b;--hover:#30384a;color-scheme:dark}}
*{box-sizing:border-box}
body{margin:0;background:var(--window);color:var(--text);font:14px/1.5 -apple-system,BlinkMacSystemFont,'Segoe UI',system-ui,sans-serif}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
input,select,button,textarea{font:inherit;color:inherit}
input,select{background:var(--panel);border:1px solid var(--border);border-radius:7px;padding:8px 10px;max-width:100%}
input:focus-visible,select:focus-visible,button:focus-visible,a:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
button{background:var(--panel);border:1px solid var(--border);border-radius:7px;padding:8px 14px;cursor:pointer}
button:hover{background:var(--hover)}
button.primary{background:var(--accent);border-color:var(--accent);color:var(--on);font-weight:600}
button.primary:hover{filter:brightness(1.08)}
nav{display:flex;gap:18px;align-items:center;padding:10px 20px;background:var(--panel);border-bottom:1px solid var(--border)}
nav b{margin-inline-end:auto}.languages{display:flex;gap:10px}.help .languages a{margin:0}nav form{margin:0}nav button{padding:4px 12px}
main{max-width:52rem;margin:28px auto;padding:0 20px}
h1{font-size:22px;margin:0 0 18px}h2{font-size:15px;margin:28px 0 10px}
ul{list-style:none;padding:0;margin:0;background:var(--panel);border:1px solid var(--border);border-radius:10px}
ul:empty{display:none}
li{display:flex;flex-wrap:wrap;gap:10px;align-items:center;padding:10px 14px;border-bottom:1px solid var(--border)}
li:last-child{border-bottom:0}li a{margin-inline-end:auto;font-weight:600}li form{display:flex;gap:6px}li input,li button{padding:4px 9px}
main form{margin:10px 0}code{word-break:break-all;background:var(--panel);border:1px solid var(--border);border-radius:6px;padding:4px 8px}
.open{font-size:16px}

.door{min-height:100vh;display:grid;grid-template-columns:minmax(20rem,28rem) 1fr}
.door .side{display:flex;flex-direction:column;justify-content:center;padding:48px clamp(24px,5vw,64px);background:var(--panel)}
.door h1{font-size:30px;letter-spacing:-.01em;margin:0 0 6px}
.door .sub{color:var(--dim);margin:0 0 34px}
.door label{display:block;font-weight:600;margin:0 0 14px}
.door label input{display:block;width:100%;margin-top:6px;font-weight:400;padding:11px 12px}
.door button{width:100%;padding:11px;margin-top:8px}
.door .note{min-height:1.5em;margin:0 0 12px;color:#b3261e}
.door .help{color:var(--dim);font-size:13px;margin:28px 0 0}
.drawing{direction:ltr;background:#23272d;display:flex;align-items:center;justify-content:center;overflow:hidden;min-height:16rem}
.drawing svg{width:100%;height:100%;max-height:100vh}
@media (max-width:760px){.door{grid-template-columns:1fr}.door .side{min-height:70vh}.drawing{display:none}}
";

/// An invented trench: contour lines, three units, a wall, a section line, north and scale.
pub(crate) const PLAN: &str = r##"<svg viewBox="0 0 800 900" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
<g fill="none" stroke="#56606d" stroke-width="1.2">
<path d="M-20 170C90 120 170 210 290 175S470 70 600 115 760 210 830 180"/>
<path d="M-20 215C100 170 180 262 300 225S480 120 604 162 750 260 830 232"/>
<path d="M-20 268C110 232 185 318 312 282S486 180 610 214 748 316 830 292"/>
<path d="M-20 700C80 640 200 742 330 705S520 612 640 668 770 735 830 712"/>
<path d="M-20 752C90 700 205 798 338 760S526 668 644 722 768 790 830 766"/>
<path d="M-20 806C100 762 210 852 346 816S532 726 650 776 766 846 830 822"/>
</g>
<rect x="150" y="300" width="500" height="340" fill="none" stroke="#cfd5dd" stroke-width="2" stroke-dasharray="14 8"/>
<g stroke-width="2.5">
<path d="M178 330L352 322 388 392 342 462 214 470 172 404Z" fill="#e74c3c" fill-opacity=".22" stroke="#e74c3c"/>
<path d="M398 356L606 340 628 450 540 498 424 470Z" fill="#27ae60" fill-opacity=".22" stroke="#27ae60"/>
<path d="M250 500L468 508 520 560 486 612 262 604 222 552Z" fill="#2f80ed" fill-opacity=".22" stroke="#2f80ed"/>
<path d="M176 488L620 512 618 548 174 522Z" fill="#f39c12" fill-opacity=".28" stroke="#f39c12"/>
</g>
<g fill="none" stroke="#f39c12" stroke-width="1.2">
<path d="M214 491L212 525M262 493L268 527M318 497L314 529M372 499L380 533M436 503L430 535M494 505L500 539M556 509L552 543"/>
</g>
<g fill="#e5e7eb" font-family="-apple-system,Segoe UI,sans-serif" font-size="17" text-anchor="middle">
<text x="272" y="398">US 1</text><text x="512" y="418">US 2</text><text x="370" y="578">US 3</text><text x="560" y="534">USM 4</text>
</g>
<path d="M112 440H688" stroke="#00bcd4" stroke-width="1.8" stroke-dasharray="22 7 4 7"/>
<g fill="#00bcd4" font-family="-apple-system,Segoe UI,sans-serif" font-size="16"><text x="92" y="446">A</text><text x="694" y="446">A'</text></g>
<g fill="#cfd5dd" stroke="#cfd5dd">
<path d="M690 300l14 40-14-10-14 10z" stroke="none"/><path d="M690 330v34" stroke-width="1.5"/>
<text x="690" y="292" text-anchor="middle" font-size="15" stroke="none" font-family="-apple-system,Segoe UI,sans-serif">N</text>
<path d="M150 668h200M150 661v14M200 664v8M250 661v14M350 661v14" stroke-width="1.6" fill="none"/>
<g stroke="none" font-size="13" font-family="-apple-system,Segoe UI,sans-serif"><text x="145" y="692">0</text><text x="244" y="692">1</text><text x="340" y="692">2 m</text></g>
</g>
</svg>"##;
