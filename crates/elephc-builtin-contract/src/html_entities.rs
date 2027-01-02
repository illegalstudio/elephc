//! Purpose:
//! php-src's HTML entity tables: the special characters and the named entities of HTML 4.01
//! and HTML 5, shared by the compiled runtime and the eval interpreter.
//!
//! Called from:
//! - The compiler's `codegen_support::runtime::strings::html_translation_data`, which encodes
//!   the tables for the runtime helpers.
//! - Magician's `htmlspecialchars()` and `htmlentities()`, through `is_entity_name()`.
//!
//! Key details:
//! - The tables were generated from PHP 8.5.10 and keep php-src's order, which is the order
//!   of the array `get_html_translation_table()` returns. An entry is
//!   `codepoint[-codepoint]:name`, code points in hex.
//! - That array holds one name per character. HTML 5 gives many characters more names, which
//!   `HTML5_ALIAS_NAMES` lists: PHP recognizes them but never writes them.

/// The special characters with the numeric apostrophe HTML 4.01 uses.
pub const SPECIAL_HTML401: &str = "22:quot,26:amp,27:#039,3c:lt,3e:gt";

/// The special characters with the named apostrophe of XML, XHTML and HTML 5.
pub const SPECIAL_APOS: &str = "22:quot,26:amp,27:apos,3c:lt,3e:gt";

/// php-src `ent_ht_html401`, also used for XHTML.
pub const ENTITIES_HTML401: &str = "\
    22:quot,26:amp,27:#039,3c:lt,3e:gt,a0:nbsp,a1:iexcl,a2:cent,a3:pound,a4:curren,a5:yen,\
    a6:brvbar,a7:sect,a8:uml,a9:copy,aa:ordf,ab:laquo,ac:not,ad:shy,ae:reg,af:macr,b0:deg,\
    b1:plusmn,b2:sup2,b3:sup3,b4:acute,b5:micro,b6:para,b7:middot,b8:cedil,b9:sup1,ba:ordm,\
    bb:raquo,bc:frac14,bd:frac12,be:frac34,bf:iquest,c0:Agrave,c1:Aacute,c2:Acirc,c3:Atilde,\
    c4:Auml,c5:Aring,c6:AElig,c7:Ccedil,c8:Egrave,c9:Eacute,ca:Ecirc,cb:Euml,cc:Igrave,\
    cd:Iacute,ce:Icirc,cf:Iuml,d0:ETH,d1:Ntilde,d2:Ograve,d3:Oacute,d4:Ocirc,d5:Otilde,d6:Ouml,\
    d7:times,d8:Oslash,d9:Ugrave,da:Uacute,db:Ucirc,dc:Uuml,dd:Yacute,de:THORN,df:szlig,\
    e0:agrave,e1:aacute,e2:acirc,e3:atilde,e4:auml,e5:aring,e6:aelig,e7:ccedil,e8:egrave,\
    e9:eacute,ea:ecirc,eb:euml,ec:igrave,ed:iacute,ee:icirc,ef:iuml,f0:eth,f1:ntilde,f2:ograve,\
    f3:oacute,f4:ocirc,f5:otilde,f6:ouml,f7:divide,f8:oslash,f9:ugrave,fa:uacute,fb:ucirc,\
    fc:uuml,fd:yacute,fe:thorn,ff:yuml,152:OElig,153:oelig,160:Scaron,161:scaron,178:Yuml,\
    192:fnof,2c6:circ,2dc:tilde,391:Alpha,392:Beta,393:Gamma,394:Delta,395:Epsilon,396:Zeta,\
    397:Eta,398:Theta,399:Iota,39a:Kappa,39b:Lambda,39c:Mu,39d:Nu,39e:Xi,39f:Omicron,3a0:Pi,\
    3a1:Rho,3a3:Sigma,3a4:Tau,3a5:Upsilon,3a6:Phi,3a7:Chi,3a8:Psi,3a9:Omega,3b1:alpha,3b2:beta,\
    3b3:gamma,3b4:delta,3b5:epsilon,3b6:zeta,3b7:eta,3b8:theta,3b9:iota,3ba:kappa,3bb:lambda,\
    3bc:mu,3bd:nu,3be:xi,3bf:omicron,3c0:pi,3c1:rho,3c2:sigmaf,3c3:sigma,3c4:tau,3c5:upsilon,\
    3c6:phi,3c7:chi,3c8:psi,3c9:omega,3d1:thetasym,3d2:upsih,3d6:piv,2002:ensp,2003:emsp,\
    2009:thinsp,200c:zwnj,200d:zwj,200e:lrm,200f:rlm,2013:ndash,2014:mdash,2018:lsquo,\
    2019:rsquo,201a:sbquo,201c:ldquo,201d:rdquo,201e:bdquo,2020:dagger,2021:Dagger,2022:bull,\
    2026:hellip,2030:permil,2032:prime,2033:Prime,2039:lsaquo,203a:rsaquo,203e:oline,2044:frasl,\
    20ac:euro,2111:image,2118:weierp,211c:real,2122:trade,2135:alefsym,2190:larr,2191:uarr,\
    2192:rarr,2193:darr,2194:harr,21b5:crarr,21d0:lArr,21d1:uArr,21d2:rArr,21d3:dArr,21d4:hArr,\
    2200:forall,2202:part,2203:exist,2205:empty,2207:nabla,2208:isin,2209:notin,220b:ni,\
    220f:prod,2211:sum,2212:minus,2217:lowast,221a:radic,221d:prop,221e:infin,2220:ang,2227:and,\
    2228:or,2229:cap,222a:cup,222b:int,2234:there4,223c:sim,2245:cong,2248:asymp,2260:ne,\
    2261:equiv,2264:le,2265:ge,2282:sub,2283:sup,2284:nsub,2286:sube,2287:supe,2295:oplus,\
    2297:otimes,22a5:perp,22c5:sdot,2308:lceil,2309:rceil,230a:lfloor,230b:rfloor,2329:lang,\
    232a:rang,25ca:loz,2660:spades,2663:clubs,2665:hearts,2666:diams";

/// php-src `ent_ht_html5`.
pub const ENTITIES_HTML5: &str = "\
    9:Tab,a:NewLine,21:excl,22:quot,23:num,24:dollar,25:percnt,26:amp,27:apos,28:lpar,29:rpar,\
    2a:ast,2b:plus,2c:comma,2e:period,2f:sol,3a:colon,3b:semi,3c:lt,3c-20d2:nvlt,3d:equals,\
    3d-20e5:bne,3e:gt,3e-20d2:nvgt,3f:quest,40:commat,5b:lbrack,5c:bsol,5d:rsqb,5e:Hat,\
    5f:lowbar,60:grave,66-6a:fjlig,7b:lbrace,7c:vert,7d:rcub,a0:nbsp,a1:iexcl,a2:cent,a3:pound,\
    a4:curren,a5:yen,a6:brvbar,a7:sect,a8:DoubleDot,a9:copy,aa:ordf,ab:laquo,ac:not,ad:shy,\
    ae:reg,af:macr,b0:deg,b1:plusmn,b2:sup2,b3:sup3,b4:DiacriticalAcute,b5:micro,b6:para,\
    b7:CenterDot,b8:Cedilla,b9:sup1,ba:ordm,bb:raquo,bc:frac14,bd:half,be:frac34,bf:iquest,\
    c0:Agrave,c1:Aacute,c2:Acirc,c3:Atilde,c4:Auml,c5:Aring,c6:AElig,c7:Ccedil,c8:Egrave,\
    c9:Eacute,ca:Ecirc,cb:Euml,cc:Igrave,cd:Iacute,ce:Icirc,cf:Iuml,d0:ETH,d1:Ntilde,d2:Ograve,\
    d3:Oacute,d4:Ocirc,d5:Otilde,d6:Ouml,d7:times,d8:Oslash,d9:Ugrave,da:Uacute,db:Ucirc,\
    dc:Uuml,dd:Yacute,de:THORN,df:szlig,e0:agrave,e1:aacute,e2:acirc,e3:atilde,e4:auml,e5:aring,\
    e6:aelig,e7:ccedil,e8:egrave,e9:eacute,ea:ecirc,eb:euml,ec:igrave,ed:iacute,ee:icirc,\
    ef:iuml,f0:eth,f1:ntilde,f2:ograve,f3:oacute,f4:ocirc,f5:otilde,f6:ouml,f7:divide,f8:oslash,\
    f9:ugrave,fa:uacute,fb:ucirc,fc:uuml,fd:yacute,fe:thorn,ff:yuml,100:Amacr,101:amacr,\
    102:Abreve,103:abreve,104:Aogon,105:aogon,106:Cacute,107:cacute,108:Ccirc,109:ccirc,\
    10a:Cdot,10b:cdot,10c:Ccaron,10d:ccaron,10e:Dcaron,10f:dcaron,110:Dstrok,111:dstrok,\
    112:Emacr,113:emacr,116:Edot,117:edot,118:Eogon,119:eogon,11a:Ecaron,11b:ecaron,11c:Gcirc,\
    11d:gcirc,11e:Gbreve,11f:gbreve,120:Gdot,121:gdot,122:Gcedil,124:Hcirc,125:hcirc,126:Hstrok,\
    127:hstrok,128:Itilde,129:itilde,12a:Imacr,12b:imacr,12e:Iogon,12f:iogon,130:Idot,\
    131:inodot,132:IJlig,133:ijlig,134:Jcirc,135:jcirc,136:Kcedil,137:kcedil,138:kgreen,\
    139:Lacute,13a:lacute,13b:Lcedil,13c:lcedil,13d:Lcaron,13e:lcaron,13f:Lmidot,140:lmidot,\
    141:Lstrok,142:lstrok,143:Nacute,144:nacute,145:Ncedil,146:ncedil,147:Ncaron,148:ncaron,\
    149:napos,14a:ENG,14b:eng,14c:Omacr,14d:omacr,150:Odblac,151:odblac,152:OElig,153:oelig,\
    154:Racute,155:racute,156:Rcedil,157:rcedil,158:Rcaron,159:rcaron,15a:Sacute,15b:sacute,\
    15c:Scirc,15d:scirc,15e:Scedil,15f:scedil,160:Scaron,161:scaron,162:Tcedil,163:tcedil,\
    164:Tcaron,165:tcaron,166:Tstrok,167:tstrok,168:Utilde,169:utilde,16a:Umacr,16b:umacr,\
    16c:Ubreve,16d:ubreve,16e:Uring,16f:uring,170:Udblac,171:udblac,172:Uogon,173:uogon,\
    174:Wcirc,175:wcirc,176:Ycirc,177:ycirc,178:Yuml,179:Zacute,17a:zacute,17b:Zdot,17c:zdot,\
    17d:Zcaron,17e:zcaron,192:fnof,1b5:imped,1f5:gacute,237:jmath,2c6:circ,2c7:Hacek,2d8:Breve,\
    2d9:dot,2da:ring,2db:ogon,2dc:DiacriticalTilde,2dd:DiacriticalDoubleAcute,311:DownBreve,\
    391:Alpha,392:Beta,393:Gamma,394:Delta,395:Epsilon,396:Zeta,397:Eta,398:Theta,399:Iota,\
    39a:Kappa,39b:Lambda,39c:Mu,39d:Nu,39e:Xi,39f:Omicron,3a0:Pi,3a1:Rho,3a3:Sigma,3a4:Tau,\
    3a5:Upsilon,3a6:Phi,3a7:Chi,3a8:Psi,3a9:Omega,3b1:alpha,3b2:beta,3b3:gamma,3b4:delta,\
    3b5:epsi,3b6:zeta,3b7:eta,3b8:theta,3b9:iota,3ba:kappa,3bb:lambda,3bc:mu,3bd:nu,3be:xi,\
    3bf:omicron,3c0:pi,3c1:rho,3c2:sigmav,3c3:sigma,3c4:tau,3c5:upsi,3c6:phi,3c7:chi,3c8:psi,\
    3c9:omega,3d1:thetasym,3d2:upsih,3d5:straightphi,3d6:piv,3dc:Gammad,3dd:gammad,3f0:varkappa,\
    3f1:rhov,3f5:straightepsilon,3f6:backepsilon,401:IOcy,402:DJcy,403:GJcy,404:Jukcy,405:DScy,\
    406:Iukcy,407:YIcy,408:Jsercy,409:LJcy,40a:NJcy,40b:TSHcy,40c:KJcy,40e:Ubrcy,40f:DZcy,\
    410:Acy,411:Bcy,412:Vcy,413:Gcy,414:Dcy,415:IEcy,416:ZHcy,417:Zcy,418:Icy,419:Jcy,41a:Kcy,\
    41b:Lcy,41c:Mcy,41d:Ncy,41e:Ocy,41f:Pcy,420:Rcy,421:Scy,422:Tcy,423:Ucy,424:Fcy,425:KHcy,\
    426:TScy,427:CHcy,428:SHcy,429:SHCHcy,42a:HARDcy,42b:Ycy,42c:SOFTcy,42d:Ecy,42e:YUcy,\
    42f:YAcy,430:acy,431:bcy,432:vcy,433:gcy,434:dcy,435:iecy,436:zhcy,437:zcy,438:icy,439:jcy,\
    43a:kcy,43b:lcy,43c:mcy,43d:ncy,43e:ocy,43f:pcy,440:rcy,441:scy,442:tcy,443:ucy,444:fcy,\
    445:khcy,446:tscy,447:chcy,448:shcy,449:shchcy,44a:hardcy,44b:ycy,44c:softcy,44d:ecy,\
    44e:yucy,44f:yacy,451:iocy,452:djcy,453:gjcy,454:jukcy,455:dscy,456:iukcy,457:yicy,\
    458:jsercy,459:ljcy,45a:njcy,45b:tshcy,45c:kjcy,45e:ubrcy,45f:dzcy,2002:ensp,2003:emsp,\
    2004:emsp13,2005:emsp14,2007:numsp,2008:puncsp,2009:ThinSpace,200a:hairsp,\
    200b:ZeroWidthSpace,200c:zwnj,200d:zwj,200e:lrm,200f:rlm,2010:hyphen,2013:ndash,2014:mdash,\
    2015:horbar,2016:Verbar,2018:OpenCurlyQuote,2019:rsquo,201a:sbquo,201c:OpenCurlyDoubleQuote,\
    201d:rdquo,201e:bdquo,2020:dagger,2021:Dagger,2022:bull,2025:nldr,2026:hellip,2030:permil,\
    2031:pertenk,2032:prime,2033:Prime,2034:tprime,2035:backprime,2039:lsaquo,203a:rsaquo,\
    203e:oline,2041:caret,2043:hybull,2044:frasl,204f:bsemi,2057:qprime,205f:MediumSpace,\
    205f-200a:ThickSpace,2060:NoBreak,2061:af,2062:InvisibleTimes,2063:ic,20ac:euro,\
    20db:TripleDot,20dc:DotDot,2102:complexes,2105:incare,210a:gscr,210b:HilbertSpace,210c:Hfr,\
    210d:Hopf,210e:planckh,210f:planck,2110:imagline,2111:Ifr,2112:lagran,2113:ell,\
    2115:naturals,2116:numero,2117:copysr,2118:wp,2119:primes,211a:rationals,211b:realine,\
    211c:Rfr,211d:Ropf,211e:rx,2122:trade,2124:Zopf,2127:mho,2128:Zfr,2129:iiota,212c:Bscr,\
    212d:Cfr,212f:escr,2130:expectation,2131:Fouriertrf,2133:Mellintrf,2134:orderof,2135:aleph,\
    2136:beth,2137:gimel,2138:daleth,2145:CapitalDifferentialD,2146:DifferentialD,\
    2147:exponentiale,2148:ImaginaryI,2153:frac13,2154:frac23,2155:frac15,2156:frac25,\
    2157:frac35,2158:frac45,2159:frac16,215a:frac56,215b:frac18,215c:frac38,215d:frac58,\
    215e:frac78,2190:larr,2191:uarr,2192:srarr,2193:darr,2194:harr,2195:UpDownArrow,\
    2196:nwarrow,2197:UpperRightArrow,2198:LowerRightArrow,2199:swarr,219a:nleftarrow,\
    219b:nrarr,219d:rarrw,219d-338:nrarrw,219e:Larr,219f:Uarr,21a0:twoheadrightarrow,21a1:Darr,\
    21a2:larrtl,21a3:rarrtl,21a4:LeftTeeArrow,21a5:UpTeeArrow,21a6:map,21a7:DownTeeArrow,\
    21a9:larrhk,21aa:rarrhk,21ab:larrlp,21ac:looparrowright,21ad:harrw,21ae:nleftrightarrow,\
    21b0:Lsh,21b1:rsh,21b2:ldsh,21b3:rdsh,21b5:crarr,21b6:curvearrowleft,21b7:curarr,21ba:olarr,\
    21bb:orarr,21bc:leftharpoonup,21bd:leftharpoondown,21be:RightUpVector,21bf:uharl,21c0:rharu,\
    21c1:rhard,21c2:RightDownVector,21c3:dharl,21c4:rightleftarrows,21c5:udarr,21c6:lrarr,\
    21c7:llarr,21c8:upuparrows,21c9:rrarr,21ca:downdownarrows,21cb:leftrightharpoons,\
    21cc:rightleftharpoons,21cd:nLeftarrow,21ce:nhArr,21cf:nrArr,21d0:DoubleLeftArrow,\
    21d1:DoubleUpArrow,21d2:Implies,21d3:Downarrow,21d4:hArr,21d5:Updownarrow,21d6:nwArr,\
    21d7:neArr,21d8:seArr,21d9:swArr,21da:lAarr,21db:rAarr,21dd:zigrarr,21e4:LeftArrowBar,\
    21e5:RightArrowBar,21f5:DownArrowUpArrow,21fd:loarr,21fe:roarr,21ff:hoarr,2200:forall,\
    2201:comp,2202:part,2202-338:npart,2203:Exists,2204:nexist,2205:empty,2207:nabla,2208:isinv,\
    2209:notin,220b:ReverseElement,220c:notniva,220f:prod,2210:Coproduct,2211:sum,2212:minus,\
    2213:MinusPlus,2214:plusdo,2216:ssetmn,2217:lowast,2218:compfn,221a:Sqrt,221d:prop,\
    221e:infin,221f:angrt,2220:angle,2220-20d2:nang,2221:angmsd,2222:angsph,2223:mid,\
    2224:nshortmid,2225:shortparallel,2226:nparallel,2227:and,2228:or,2229:cap,2229-fe00:caps,\
    222a:cup,222a-fe00:cups,222b:Integral,222c:Int,222d:tint,222e:ContourIntegral,\
    222f:DoubleContourIntegral,2230:Cconint,2231:cwint,2232:cwconint,2233:awconint,2234:there4,\
    2235:Because,2236:ratio,2237:Colon,2238:minusd,223a:mDDot,223b:homtht,223c:sim,\
    223c-20d2:nvsim,223d:bsim,223d-331:race,223e:ac,223e-333:acE,223f:acd,2240:wr,2241:NotTilde,\
    2242:esim,2242-338:nesim,2243:simeq,2244:nsime,2245:TildeFullEqual,2246:simne,2247:ncong,\
    2248:approx,2249:napprox,224a:ape,224b:apid,224b-338:napid,224c:bcong,224d:CupCap,\
    224d-20d2:nvap,224e:bump,224e-338:nbump,224f:HumpEqual,224f-338:nbumpe,2250:esdot,\
    2250-338:nedot,2251:doteqdot,2252:fallingdotseq,2253:risingdotseq,2254:coloneq,2255:eqcolon,\
    2256:ecir,2257:circeq,2259:wedgeq,225a:veeeq,225c:triangleq,225f:equest,2260:NotEqual,\
    2261:Congruent,2261-20e5:bnequiv,2262:NotCongruent,2264:leq,2264-20d2:nvle,2265:ge,\
    2265-20d2:nvge,2266:lE,2266-338:nlE,2267:geqq,2267-338:NotGreaterFullEqual,2268:lneqq,\
    2268-fe00:lvertneqq,2269:gneqq,2269-fe00:gvertneqq,226a:ll,226a-338:nLtv,226a-20d2:nLt,\
    226b:gg,226b-338:NotGreaterGreater,226b-20d2:nGt,226c:between,226d:NotCupCap,226e:NotLess,\
    226f:ngtr,2270:NotLessEqual,2271:ngeq,2272:LessTilde,2273:GreaterTilde,2274:nlsim,\
    2275:ngsim,2276:lessgtr,2277:gl,2278:ntlg,2279:NotGreaterLess,227a:prec,227b:succ,\
    227c:PrecedesSlantEqual,227d:succcurlyeq,227e:precsim,227f:SucceedsTilde,\
    227f-338:NotSucceedsTilde,2280:npr,2281:NotSucceeds,2282:sub,2282-20d2:vnsub,2283:sup,\
    2283-20d2:nsupset,2284:nsub,2285:nsup,2286:SubsetEqual,2287:supe,2288:NotSubsetEqual,\
    2289:NotSupersetEqual,228a:subsetneq,228a-fe00:vsubne,228b:supsetneq,228b-fe00:vsupne,\
    228d:cupdot,228e:UnionPlus,228f:sqsub,228f-338:NotSquareSubset,2290:sqsupset,\
    2290-338:NotSquareSuperset,2291:SquareSubsetEqual,2292:SquareSupersetEqual,2293:sqcap,\
    2293-fe00:sqcaps,2294:sqcup,2294-fe00:sqcups,2295:CirclePlus,2296:ominus,2297:CircleTimes,\
    2298:osol,2299:CircleDot,229a:ocir,229b:oast,229d:odash,229e:boxplus,229f:boxminus,\
    22a0:timesb,22a1:sdotb,22a2:vdash,22a3:dashv,22a4:DownTee,22a5:perp,22a7:models,\
    22a8:DoubleRightTee,22a9:Vdash,22aa:Vvdash,22ab:VDash,22ac:nvdash,22ad:nvDash,22ae:nVdash,\
    22af:nVDash,22b0:prurel,22b2:vartriangleleft,22b3:vrtri,22b4:LeftTriangleEqual,\
    22b4-20d2:nvltrie,22b5:RightTriangleEqual,22b5-20d2:nvrtrie,22b6:origof,22b7:imof,\
    22b8:mumap,22b9:hercon,22ba:intcal,22bb:veebar,22bd:barvee,22be:angrtvb,22bf:lrtri,\
    22c0:xwedge,22c1:xvee,22c2:bigcap,22c3:bigcup,22c4:diamond,22c5:sdot,22c6:Star,22c7:divonx,\
    22c8:bowtie,22c9:ltimes,22ca:rtimes,22cb:lthree,22cc:rthree,22cd:backsimeq,22ce:curlyvee,\
    22cf:curlywedge,22d0:Sub,22d1:Supset,22d2:Cap,22d3:Cup,22d4:pitchfork,22d5:epar,\
    22d6:lessdot,22d7:gtrdot,22d8:Ll,22d8-338:nLl,22d9:Gg,22d9-338:nGg,22da:lesseqgtr,\
    22da-fe00:lesg,22db:gtreqless,22db-fe00:gesl,22de:curlyeqprec,22df:cuesc,\
    22e0:NotPrecedesSlantEqual,22e1:NotSucceedsSlantEqual,22e2:NotSquareSubsetEqual,\
    22e3:NotSquareSupersetEqual,22e6:lnsim,22e7:gnsim,22e8:precnsim,22e9:scnsim,22ea:nltri,\
    22eb:ntriangleright,22ec:nltrie,22ed:NotRightTriangleEqual,22ee:vellip,22ef:ctdot,\
    22f0:utdot,22f1:dtdot,22f2:disin,22f3:isinsv,22f4:isins,22f5:isindot,22f5-338:notindot,\
    22f6:notinvc,22f7:notinvb,22f9:isinE,22f9-338:notinE,22fa:nisd,22fb:xnis,22fc:nis,\
    22fd:notnivc,22fe:notnivb,2305:barwed,2306:doublebarwedge,2308:lceil,2309:RightCeiling,\
    230a:LeftFloor,230b:RightFloor,230c:drcrop,230d:dlcrop,230e:urcrop,230f:ulcrop,2310:bnot,\
    2312:profline,2313:profsurf,2315:telrec,2316:target,231c:ulcorner,231d:urcorner,\
    231e:llcorner,231f:drcorn,2322:frown,2323:smile,232d:cylcty,232e:profalar,2336:topbot,\
    233d:ovbar,233f:solbar,237c:angzarr,23b0:lmoust,23b1:rmoust,23b4:OverBracket,23b5:bbrk,\
    23b6:bbrktbrk,23dc:OverParenthesis,23dd:UnderParenthesis,23de:OverBrace,23df:UnderBrace,\
    23e2:trpezium,23e7:elinters,2423:blank,24c8:oS,2500:HorizontalLine,2502:boxv,250c:boxdr,\
    2510:boxdl,2514:boxur,2518:boxul,251c:boxvr,2524:boxvl,252c:boxhd,2534:boxhu,253c:boxvh,\
    2550:boxH,2551:boxV,2552:boxdR,2553:boxDr,2554:boxDR,2555:boxdL,2556:boxDl,2557:boxDL,\
    2558:boxuR,2559:boxUr,255a:boxUR,255b:boxuL,255c:boxUl,255d:boxUL,255e:boxvR,255f:boxVr,\
    2560:boxVR,2561:boxvL,2562:boxVl,2563:boxVL,2564:boxHd,2565:boxhD,2566:boxHD,2567:boxHu,\
    2568:boxhU,2569:boxHU,256a:boxvH,256b:boxVh,256c:boxVH,2580:uhblk,2584:lhblk,2588:block,\
    2591:blk14,2592:blk12,2593:blk34,25a1:Square,25aa:squarf,25ab:EmptyVerySmallSquare,\
    25ad:rect,25ae:marker,25b1:fltns,25b3:bigtriangleup,25b4:blacktriangle,25b5:triangle,\
    25b8:blacktriangleright,25b9:rtri,25bd:bigtriangledown,25be:blacktriangledown,\
    25bf:triangledown,25c2:blacktriangleleft,25c3:ltri,25ca:lozenge,25cb:cir,25ec:tridot,\
    25ef:bigcirc,25f8:ultri,25f9:urtri,25fa:lltri,25fb:EmptySmallSquare,25fc:FilledSmallSquare,\
    2605:starf,2606:star,260e:phone,2640:female,2642:male,2660:spadesuit,2663:clubs,2665:hearts,\
    2666:diamondsuit,266a:sung,266d:flat,266e:natur,266f:sharp,2713:check,2717:cross,\
    2720:maltese,2736:sext,2758:VerticalSeparator,2772:lbbrk,2773:rbbrk,27c8:bsolhsub,\
    27c9:suphsol,27e6:LeftDoubleBracket,27e7:RightDoubleBracket,27e8:langle,\
    27e9:RightAngleBracket,27ea:Lang,27eb:Rang,27ec:loang,27ed:roang,27f5:longleftarrow,\
    27f6:LongRightArrow,27f7:LongLeftRightArrow,27f8:xlArr,27f9:DoubleLongRightArrow,27fa:xhArr,\
    27fc:xmap,27ff:dzigrarr,2902:nvlArr,2903:nvrArr,2904:nvHarr,2905:Map,290c:lbarr,290d:bkarow,\
    290e:lBarr,290f:dbkarow,2910:drbkarow,2911:DDotrahd,2912:UpArrowBar,2913:DownArrowBar,\
    2916:Rarrtl,2919:latail,291a:ratail,291b:lAtail,291c:rAtail,291d:larrfs,291e:rarrfs,\
    291f:larrbfs,2920:rarrbfs,2923:nwarhk,2924:nearhk,2925:searhk,2926:swarhk,2927:nwnear,\
    2928:toea,2929:seswar,292a:swnwar,2933:rarrc,2933-338:nrarrc,2935:cudarrr,2936:ldca,\
    2937:rdca,2938:cudarrl,2939:larrpl,293c:curarrm,293d:cularrp,2945:rarrpl,2948:harrcir,\
    2949:Uarrocir,294a:lurdshar,294b:ldrushar,294e:LeftRightVector,294f:RightUpDownVector,\
    2950:DownLeftRightVector,2951:LeftUpDownVector,2952:LeftVectorBar,2953:RightVectorBar,\
    2954:RightUpVectorBar,2955:RightDownVectorBar,2956:DownLeftVectorBar,\
    2957:DownRightVectorBar,2958:LeftUpVectorBar,2959:LeftDownVectorBar,295a:LeftTeeVector,\
    295b:RightTeeVector,295c:RightUpTeeVector,295d:RightDownTeeVector,295e:DownLeftTeeVector,\
    295f:DownRightTeeVector,2960:LeftUpTeeVector,2961:LeftDownTeeVector,2962:lHar,2963:uHar,\
    2964:rHar,2965:dHar,2966:luruhar,2967:ldrdhar,2968:ruluhar,2969:rdldhar,296a:lharul,\
    296b:llhard,296c:rharul,296d:lrhard,296e:udhar,296f:ReverseUpEquilibrium,2970:RoundImplies,\
    2971:erarr,2972:simrarr,2973:larrsim,2974:rarrsim,2975:rarrap,2976:ltlarr,2978:gtrarr,\
    2979:subrarr,297b:suplarr,297c:lfisht,297d:rfisht,297e:ufisht,297f:dfisht,2985:lopar,\
    2986:ropar,298b:lbrke,298c:rbrke,298d:lbrkslu,298e:rbrksld,298f:lbrksld,2990:rbrkslu,\
    2991:langd,2992:rangd,2993:lparlt,2994:rpargt,2995:gtlPar,2996:ltrPar,299a:vzigzag,\
    299c:vangrt,299d:angrtvbd,29a4:ange,29a5:range,29a6:dwangle,29a7:uwangle,29a8:angmsdaa,\
    29a9:angmsdab,29aa:angmsdac,29ab:angmsdad,29ac:angmsdae,29ad:angmsdaf,29ae:angmsdag,\
    29af:angmsdah,29b0:bemptyv,29b1:demptyv,29b2:cemptyv,29b3:raemptyv,29b4:laemptyv,29b5:ohbar,\
    29b6:omid,29b7:opar,29b9:operp,29bb:olcross,29bc:odsold,29be:olcir,29bf:ofcir,29c0:olt,\
    29c1:ogt,29c2:cirscir,29c3:cirE,29c4:solb,29c5:bsolb,29c9:boxbox,29cd:trisb,29ce:rtriltri,\
    29cf:LeftTriangleBar,29cf-338:NotLeftTriangleBar,29d0:RightTriangleBar,\
    29d0-338:NotRightTriangleBar,29dc:iinfin,29dd:infintie,29de:nvinfin,29e3:eparsl,\
    29e4:smeparsl,29e5:eqvparsl,29eb:lozf,29f4:RuleDelayed,29f6:dsol,2a00:xodot,2a01:bigoplus,\
    2a02:bigotimes,2a04:biguplus,2a06:bigsqcup,2a0c:iiiint,2a0d:fpartint,2a10:cirfnint,\
    2a11:awint,2a12:rppolint,2a13:scpolint,2a14:npolint,2a15:pointint,2a16:quatint,\
    2a17:intlarhk,2a22:pluscir,2a23:plusacir,2a24:simplus,2a25:plusdu,2a26:plussim,2a27:plustwo,\
    2a29:mcomma,2a2a:minusdu,2a2d:loplus,2a2e:roplus,2a2f:Cross,2a30:timesd,2a31:timesbar,\
    2a33:smashp,2a34:lotimes,2a35:rotimes,2a36:otimesas,2a37:Otimes,2a38:odiv,2a39:triplus,\
    2a3a:triminus,2a3b:tritime,2a3c:iprod,2a3f:amalg,2a40:capdot,2a42:ncup,2a43:ncap,\
    2a44:capand,2a45:cupor,2a46:cupcap,2a47:capcup,2a48:cupbrcap,2a49:capbrcup,2a4a:cupcup,\
    2a4b:capcap,2a4c:ccups,2a4d:ccaps,2a50:ccupssm,2a53:And,2a54:Or,2a55:andand,2a56:oror,\
    2a57:orslope,2a58:andslope,2a5a:andv,2a5b:orv,2a5c:andd,2a5d:ord,2a5f:wedbar,2a66:sdote,\
    2a6a:simdot,2a6d:congdot,2a6d-338:ncongdot,2a6e:easter,2a6f:apacir,2a70:apE,2a70-338:napE,\
    2a71:eplus,2a72:pluse,2a73:Esim,2a74:Colone,2a75:Equal,2a77:ddotseq,2a78:equivDD,2a79:ltcir,\
    2a7a:gtcir,2a7b:ltquest,2a7c:gtquest,2a7d:les,2a7d-338:nles,2a7e:ges,2a7e-338:nges,\
    2a7f:lesdot,2a80:gesdot,2a81:lesdoto,2a82:gesdoto,2a83:lesdotor,2a84:gesdotol,2a85:lap,\
    2a86:gap,2a87:lne,2a88:gne,2a89:lnap,2a8a:gnap,2a8b:lesseqqgtr,2a8c:gEl,2a8d:lsime,\
    2a8e:gsime,2a8f:lsimg,2a90:gsiml,2a91:lgE,2a92:glE,2a93:lesges,2a94:gesles,2a95:els,\
    2a96:egs,2a97:elsdot,2a98:egsdot,2a99:el,2a9a:eg,2a9d:siml,2a9e:simg,2a9f:simlE,2aa0:simgE,\
    2aa1:LessLess,2aa1-338:NotNestedLessLess,2aa2:GreaterGreater,\
    2aa2-338:NotNestedGreaterGreater,2aa4:glj,2aa5:gla,2aa6:ltcc,2aa7:gtcc,2aa8:lescc,\
    2aa9:gescc,2aaa:smt,2aab:lat,2aac:smte,2aac-fe00:smtes,2aad:late,2aad-fe00:lates,2aae:bumpE,\
    2aaf:preceq,2aaf-338:NotPrecedesEqual,2ab0:SucceedsEqual,2ab0-338:NotSucceedsEqual,2ab3:prE,\
    2ab4:scE,2ab5:precneqq,2ab6:scnE,2ab7:precapprox,2ab8:succapprox,2ab9:precnapprox,\
    2aba:succnapprox,2abb:Pr,2abc:Sc,2abd:subdot,2abe:supdot,2abf:subplus,2ac0:supplus,\
    2ac1:submult,2ac2:supmult,2ac3:subedot,2ac4:supedot,2ac5:subE,2ac5-338:nsubE,2ac6:supseteqq,\
    2ac6-338:nsupseteqq,2ac7:subsim,2ac8:supsim,2acb:subsetneqq,2acb-fe00:vsubnE,2acc:supnE,\
    2acc-fe00:varsupsetneqq,2acf:csub,2ad0:csup,2ad1:csube,2ad2:csupe,2ad3:subsup,2ad4:supsub,\
    2ad5:subsub,2ad6:supsup,2ad7:suphsub,2ad8:supdsub,2ad9:forkv,2ada:topfork,2adb:mlcp,\
    2ae4:Dashv,2ae6:Vdashl,2ae7:Barv,2ae8:vBar,2ae9:vBarv,2aeb:Vbar,2aec:Not,2aed:bNot,\
    2aee:rnmid,2aef:cirmid,2af0:midcir,2af1:topcir,2af2:nhpar,2af3:parsim,2afd:parsl,\
    2afd-20e5:nparsl,fb00:fflig,fb01:filig,fb02:fllig,fb03:ffilig,fb04:ffllig,1d49c:Ascr,\
    1d49e:Cscr,1d49f:Dscr,1d4a2:Gscr,1d4a5:Jscr,1d4a6:Kscr,1d4a9:Nscr,1d4aa:Oscr,1d4ab:Pscr,\
    1d4ac:Qscr,1d4ae:Sscr,1d4af:Tscr,1d4b0:Uscr,1d4b1:Vscr,1d4b2:Wscr,1d4b3:Xscr,1d4b4:Yscr,\
    1d4b5:Zscr,1d4b6:ascr,1d4b7:bscr,1d4b8:cscr,1d4b9:dscr,1d4bb:fscr,1d4bd:hscr,1d4be:iscr,\
    1d4bf:jscr,1d4c0:kscr,1d4c1:lscr,1d4c2:mscr,1d4c3:nscr,1d4c5:pscr,1d4c6:qscr,1d4c7:rscr,\
    1d4c8:sscr,1d4c9:tscr,1d4ca:uscr,1d4cb:vscr,1d4cc:wscr,1d4cd:xscr,1d4ce:yscr,1d4cf:zscr,\
    1d504:Afr,1d505:Bfr,1d507:Dfr,1d508:Efr,1d509:Ffr,1d50a:Gfr,1d50d:Jfr,1d50e:Kfr,1d50f:Lfr,\
    1d510:Mfr,1d511:Nfr,1d512:Ofr,1d513:Pfr,1d514:Qfr,1d516:Sfr,1d517:Tfr,1d518:Ufr,1d519:Vfr,\
    1d51a:Wfr,1d51b:Xfr,1d51c:Yfr,1d51e:afr,1d51f:bfr,1d520:cfr,1d521:dfr,1d522:efr,1d523:ffr,\
    1d524:gfr,1d525:hfr,1d526:ifr,1d527:jfr,1d528:kfr,1d529:lfr,1d52a:mfr,1d52b:nfr,1d52c:ofr,\
    1d52d:pfr,1d52e:qfr,1d52f:rfr,1d530:sfr,1d531:tfr,1d532:ufr,1d533:vfr,1d534:wfr,1d535:xfr,\
    1d536:yfr,1d537:zfr,1d538:Aopf,1d539:Bopf,1d53b:Dopf,1d53c:Eopf,1d53d:Fopf,1d53e:Gopf,\
    1d540:Iopf,1d541:Jopf,1d542:Kopf,1d543:Lopf,1d544:Mopf,1d546:Oopf,1d54a:Sopf,1d54b:Topf,\
    1d54c:Uopf,1d54d:Vopf,1d54e:Wopf,1d54f:Xopf,1d550:Yopf,1d552:aopf,1d553:bopf,1d554:copf,\
    1d555:dopf,1d556:eopf,1d557:fopf,1d558:gopf,1d559:hopf,1d55a:iopf,1d55b:jopf,1d55c:kopf,\
    1d55d:lopf,1d55e:mopf,1d55f:nopf,1d560:oopf,1d561:popf,1d562:qopf,1d563:ropf,1d564:sopf,\
    1d565:topf,1d566:uopf,1d567:vopf,1d568:wopf,1d569:xopf,1d56a:yopf,1d56b:zopf";

/// The HTML 5 entity names PHP recognizes that `ENTITIES_HTML5` does not hold.
pub const HTML5_ALIAS_NAMES: &str = "\
    AMP,ApplyFunction,Assign,Backslash,Barwed,Bernoullis,Bumpeq,COPY,Cayleys,CircleMinus,\
    ClockwiseContourIntegral,CloseCurlyDoubleQuote,CloseCurlyQuote,Conint,Copf,\
    CounterClockwiseContourIntegral,DD,Del,DiacriticalDot,DiacriticalGrave,Diamond,Dot,DotEqual,\
    DoubleDownArrow,DoubleLeftRightArrow,DoubleLeftTee,DoubleLongLeftArrow,DoubleLongLeftRightArrow,\
    DoubleRightArrow,DoubleUpDownArrow,DoubleVerticalBar,DownArrow,DownLeftVector,DownRightVector,\
    Element,EqualTilde,Equilibrium,Escr,ExponentialE,FilledVerySmallSquare,ForAll,Fscr,GT,\
    GreaterEqual,GreaterEqualLess,GreaterFullEqual,GreaterLess,GreaterSlantEqual,Gt,Hscr,\
    HumpDownHump,Im,Intersection,InvisibleComma,Iscr,LT,Laplacetrf,LeftAngleBracket,LeftArrow,\
    LeftArrowRightArrow,LeftCeiling,LeftDownVector,LeftRightArrow,LeftTee,LeftTriangle,LeftUpVector,\
    LeftVector,Leftarrow,Leftrightarrow,LessEqualGreater,LessFullEqual,LessGreater,LessSlantEqual,\
    Lleftarrow,LongLeftArrow,Longleftarrow,Longleftrightarrow,Longrightarrow,LowerLeftArrow,Lscr,Lt,\
    Mscr,NegativeMediumSpace,NegativeThickSpace,NegativeThinSpace,NegativeVeryThinSpace,\
    NestedGreaterGreater,NestedLessLess,NonBreakingSpace,Nopf,NotDoubleVerticalBar,NotElement,\
    NotEqualTilde,NotExists,NotGreater,NotGreaterEqual,NotGreaterSlantEqual,NotGreaterTilde,\
    NotHumpDownHump,NotHumpEqual,NotLeftTriangle,NotLeftTriangleEqual,NotLessGreater,NotLessLess,\
    NotLessSlantEqual,NotLessTilde,NotPrecedes,NotReverseElement,NotRightTriangle,NotSubset,\
    NotSuperset,NotTildeEqual,NotTildeFullEqual,NotTildeTilde,NotVerticalBar,OverBar,PartialD,\
    PlusMinus,Poincareplane,Popf,Precedes,PrecedesEqual,PrecedesTilde,Product,Proportion,\
    Proportional,QUOT,Qopf,RBarr,REG,Rarr,Re,ReverseEquilibrium,RightArrow,RightArrowLeftArrow,\
    RightTee,RightTeeArrow,RightTriangle,RightVector,Rightarrow,Rrightarrow,Rscr,Rsh,ShortDownArrow,\
    ShortLeftArrow,ShortRightArrow,ShortUpArrow,SmallCircle,SquareIntersection,SquareSubset,\
    SquareSuperset,SquareUnion,Subset,Succeeds,SucceedsSlantEqual,SuchThat,Sum,Sup,Superset,\
    SupersetEqual,TRADE,Therefore,Tilde,TildeEqual,TildeTilde,UnderBar,UnderBracket,Union,UpArrow,\
    UpArrowDownArrow,UpEquilibrium,UpTee,Uparrow,UpperLeftArrow,Upsi,Vee,Vert,VerticalBar,\
    VerticalLine,VerticalTilde,VeryThinSpace,Wedge,acute,alefsym,ang,angst,ap,approxeq,asymp,\
    asympeq,backcong,backsim,barwedge,becaus,because,bepsi,bernou,bigodot,bigstar,bigvee,bigwedge,\
    blacklozenge,blacksquare,bot,bottom,boxh,boxtimes,bprime,breve,bsime,bullet,bumpe,bumpeq,caron,\
    cedil,centerdot,checkmark,circlearrowleft,circlearrowright,circledR,circledS,circledast,\
    circledcirc,circleddash,cire,clubsuit,colone,complement,cong,conint,coprod,cuepr,cularr,\
    curlyeqsucc,curvearrowright,cuvee,cuwed,dArr,dash,dblac,dd,ddagger,ddarr,dharr,diam,diams,die,\
    digamma,div,divideontimes,dlcorn,doteq,dotminus,dotplus,dotsquare,downarrow,downharpoonleft,\
    downharpoonright,dtri,dtrif,duarr,duhar,eDDot,eDot,ecolon,ee,efDot,emptyset,emptyv,epsilon,\
    epsiv,eqcirc,eqsim,eqslantgtr,eqslantless,equiv,erDot,exist,fork,frac12,gE,gel,geq,geqslant,ggg,\
    gnE,gnapprox,gneq,gsim,gtdot,gtrapprox,gtreqqless,gtrless,gtrsim,gvnE,hamilt,hbar,heartsuit,\
    hksearow,hkswarow,hookleftarrow,hookrightarrow,hslash,iff,ii,iiint,image,imagpart,imath,in,int,\
    integers,intercal,intprod,isin,it,kappav,lArr,lEg,lang,larrb,lcub,ldquo,ldquor,le,leftarrow,\
    leftarrowtail,leftleftarrows,leftrightarrow,leftrightarrows,leftrightsquigarrow,leftthreetimes,\
    leg,leqq,leqslant,lessapprox,lesssim,lfloor,lg,lhard,lharu,lmoustache,lnE,lnapprox,lneq,lobrk,\
    longleftrightarrow,longmapsto,longrightarrow,looparrowleft,loz,lrcorner,lrhar,lsh,lsim,lsqb,\
    lsquo,lsquor,ltdot,ltrie,ltrif,lvnE,malt,mapsto,mapstodown,mapstoleft,mapstoup,measuredangle,\
    midast,middot,minusb,mldr,mnplus,mp,mstpos,multimap,nGtv,nLeftrightarrow,nRightarrow,nap,\
    natural,ne,nearr,nearrow,nequiv,nesear,nexists,ngE,nge,ngeqq,ngeqslant,ngt,nharr,ni,niv,nlArr,\
    nlarr,nle,nleq,nleqq,nleqslant,nless,nlt,nmid,notinva,notni,npar,nprcue,npre,nprec,npreceq,\
    nrightarrow,nrtri,nrtrie,nsc,nsccue,nsce,nshortparallel,nsim,nsimeq,nsmid,nspar,nsqsube,nsqsupe,\
    nsube,nsubset,nsubseteq,nsubseteqq,nsucc,nsucceq,nsupE,nsupe,nsupseteq,ntgl,ntriangleleft,\
    ntrianglelefteq,ntrianglerighteq,nwarr,odot,ohm,oint,oplus,order,oscr,otimes,par,parallel,phiv,\
    phmmat,plankv,plusb,pm,pr,prap,prcue,pre,preccurlyeq,prnE,prnap,prnsim,propto,prsim,qint,\
    quaternions,questeq,rArr,rBarr,radic,rang,rangle,rarr,rarrb,rarrlp,rbarr,rbrace,rbrack,rceil,\
    rdquor,real,realpart,reals,rfloor,rightarrow,rightarrowtail,rightharpoondown,rightharpoonup,\
    rightrightarrows,rightsquigarrow,rightthreetimes,rlarr,rlhar,rmoustache,robrk,rsquor,rtrie,\
    rtrif,sc,scap,sccue,sce,scnap,scsim,searr,searrow,setminus,setmn,sfrown,shortmid,sigmaf,sime,\
    slarr,smallsetminus,smid,spades,spar,sqsube,sqsubset,sqsubseteq,sqsup,sqsupe,sqsupseteq,squ,\
    square,squf,ssmile,sstarf,strns,sube,subnE,subne,subset,subseteq,subseteqq,succeq,succneqq,\
    succnsim,succsim,supE,supne,supset,supseteq,supsetneqq,swarrow,tbrk,tdot,therefore,thetav,\
    thickapprox,thicksim,thinsp,thkap,thksim,tilde,top,tosa,triangleleft,trianglelefteq,\
    triangleright,trianglerighteq,trie,twixt,twoheadleftarrow,uArr,uharr,ulcorn,uml,uparrow,\
    updownarrow,upharpoonleft,upharpoonright,uplus,upsilon,urcorn,utri,utrif,uuarr,vArr,vDash,\
    varepsilon,varnothing,varphi,varpi,varpropto,varr,varrho,varsigma,varsubsetneq,varsubsetneqq,\
    varsupsetneq,vartheta,vartriangleright,vee,verbar,vltri,vnsup,vprop,vsupnE,wedge,weierp,wreath,\
    xcap,xcirc,xcup,xdtri,xharr,xlarr,xoplus,xotime,xrArr,xrarr,xsqcup,xuplus,xutri,zeetrf";

/// Bits of an `ENT_*` flag set that select the document type.
pub const DOCTYPE_MASK: i64 = 48;
/// `ENT_HTML401`, the document type without a bit.
pub const DOCTYPE_HTML401: i64 = 0;
/// `ENT_XML1`.
pub const DOCTYPE_XML1: i64 = 16;
/// `ENT_XHTML`.
pub const DOCTYPE_XHTML: i64 = 32;

/// Returns whether `name`, without its `&` and `;`, is an entity of the document type that
/// `flags` selects: the five of XML, those of HTML 4.01, the same plus `apos` for XHTML, or
/// those of HTML 5. Names are case sensitive.
pub fn is_entity_name(flags: i64, name: &[u8]) -> bool {
    let listed = |table: &str| {
        table.split(',').any(|entry| entry.split_once(':').is_some_and(|(_, known)| known.as_bytes() == name))
    };
    match flags & DOCTYPE_MASK {
        DOCTYPE_HTML401 => listed(ENTITIES_HTML401),
        DOCTYPE_XML1 => listed(SPECIAL_APOS),
        DOCTYPE_XHTML => listed(SPECIAL_APOS) || listed(ENTITIES_HTML401),
        _ => listed(ENTITIES_HTML5) || HTML5_ALIAS_NAMES.split(',').any(|known| known.as_bytes() == name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the name lists together hold the 2125 entities of HTML 5, each once.
    #[test]
    fn html5_names_are_complete_and_unique() {
        let mut names: Vec<&str> = ENTITIES_HTML5
            .split(',')
            .map(|entry| entry.split_once(':').expect("an entity is codes:name").1)
            .chain(HTML5_ALIAS_NAMES.split(','))
            .collect();
        assert_eq!(names.len(), 2125);
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 2125);
        assert!(names.iter().all(|name| name.bytes().all(|byte| byte.is_ascii_alphanumeric())));
    }

    /// Verifies each document type knows its own names.
    #[test]
    fn entity_names_depend_on_the_document_type() {
        for (name, known) in [
            ("amp", [true, true, true, true]),
            ("apos", [false, true, true, true]),
            ("eacute", [true, false, true, true]),
            ("NotEqualTilde", [false, false, false, true]),
            ("AMP", [false, false, false, true]),
            ("Amp", [false, false, false, false]),
        ] {
            for (doctype, known) in [0, 16, 32, 48].into_iter().zip(known) {
                assert_eq!(is_entity_name(doctype, name.as_bytes()), known, "{name} {doctype}");
            }
        }
    }
}
