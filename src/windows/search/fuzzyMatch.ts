/** 有界模糊匹配：精确/前缀/包含优先，随后是简称、顺序字符、拼音和单个错字。 */
import { pinyin } from "pinyin-pro";

export interface MatchScore { rank: number; penalty: number }
export const foldText = (value: string) => value.normalize("NFKC").trim().toLocaleLowerCase();
export function textWords(value: string): string[] {
  return foldText(value.normalize("NFKC").replace(/([a-z0-9])([A-Z])/g,"$1 $2").replace(/([A-Z])([A-Z][a-z])/g,"$1 $2")).split(/[^\p{L}\p{N}]+/u).filter(Boolean);
}

interface PinyinForms { full: string; initials: string }
const PINYIN_CACHE_LIMIT = 4096;
const MAX_PINYIN_FORMS = 8;
const pinyinCache = new Map<string, PinyinForms[] | null>();
const HAS_CJK = /[\u3400-\u9fff\uf900-\ufaff]/u;
const ASCII_LETTERS = /^[a-z]+$/;

function plainReading(value: string): string {
  return value
    .toLowerCase()
    .replace(/ü/g, "v")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/[^a-z]/g, "");
}

/** 仅缓存含中文的名称；没有中文时直接返回 null，不参与拼音路径。 */
function pinyinForms(value: string): PinyinForms[] | null {
  if (!HAS_CJK.test(value)) return null;
  const cached = pinyinCache.get(value);
  if (cached !== undefined) return cached;
  let forms: PinyinForms[] = [{ full: "", initials: "" }];
  try {
    const parts = pinyin(value, { toneType: "none", type: "all", nonZh: "consecutive", v: true });
    for (const part of parts) {
      if (part.isZh) {
        const readings: string[] = [];
        for (const raw of [part.pinyin, ...(part.polyphonic || [])]) {
          const reading = plainReading(raw);
          if (reading && !readings.includes(reading)) readings.push(reading);
        }
        if (!readings.length) continue;
        const next: PinyinForms[] = [];
        for (const form of forms) {
          for (const reading of readings) {
            if (next.length >= MAX_PINYIN_FORMS) break;
            next.push({ full: form.full + reading, initials: form.initials + reading[0] });
          }
          if (next.length >= MAX_PINYIN_FORMS) break;
        }
        if (next.length) forms = next;
      } else {
        const ascii = part.origin.normalize("NFKC").toLowerCase().replace(/[^a-z0-9]/g, "");
        for (const form of forms) {
          form.full += ascii;
          form.initials += ascii;
        }
      }
    }
  } catch {
    forms = [];
  }
  const result = forms.filter((form) => form.full);
  const cachedValue = result.length ? result : null;
  if (pinyinCache.size >= PINYIN_CACHE_LIMIT) pinyinCache.clear();
  pinyinCache.set(value, cachedValue);
  return cachedValue;
}

/** 全拼与首字母只在查询为至少两个 ASCII 字母时生效，避免和直接文本匹配抢优先级。 */
function pinyinScore(value: string, needle: string): MatchScore | null {
  if (needle.length < 2 || !ASCII_LETTERS.test(needle)) return null;
  const forms = pinyinForms(value);
  if (!forms) return null;
  let best: MatchScore | null = null;
  const consider = (score: MatchScore) => {
    if (!best || score.rank < best.rank || (score.rank === best.rank && score.penalty < best.penalty)) best = score;
  };
  for (const { full, initials } of forms) {
    if (full === needle) consider({ rank: 3, penalty: 0 });
    else if (full.startsWith(needle)) consider({ rank: 3, penalty: Math.min(32, full.length - needle.length) + 1 });
    if (initials === needle) consider({ rank: 3, penalty: 2 });
    else if (initials.startsWith(needle)) consider({ rank: 3, penalty: Math.min(32, initials.length - needle.length) + 3 });
    const fullIndex = full.indexOf(needle);
    if (fullIndex >= 0) consider({ rank: 4, penalty: Math.min(64, fullIndex) });
    const initialIndex = initials.indexOf(needle);
    if (initialIndex >= 0) consider({ rank: 4, penalty: 64 + Math.min(64, initialIndex) });
  }
  return best;
}

function prefer(pinyinMatch: MatchScore | null, literal: MatchScore): MatchScore {
  if (!pinyinMatch) return literal;
  if (pinyinMatch.rank !== literal.rank) return pinyinMatch.rank < literal.rank ? pinyinMatch : literal;
  return pinyinMatch.penalty < literal.penalty ? pinyinMatch : literal;
}

function oneEdit(a:string,b:string):boolean {
  const left=[...a],right=[...b];
  if(Math.abs(left.length-right.length)>1)return false;
  const same=(x:string[],y:string[])=>x.length===y.length&&x.every((value,index)=>value===y[index]);
  let index=0;while(index<Math.min(left.length,right.length)&&left[index]===right[index])index++;
  if(index===Math.min(left.length,right.length))return true;
  if(left.length===right.length)return same(left.slice(index+1),right.slice(index+1))
    || (index+1<left.length&&left[index]===right[index+1]&&left[index+1]===right[index]&&same(left.slice(index+2),right.slice(index+2)));
  return left.length>right.length?same(left.slice(index+1),right.slice(index)):same(left.slice(index),right.slice(index+1));
}
export function scoreText(value:string,query:string):MatchScore|null {
  const text=foldText(value),needle=foldText(query);
  if(!needle)return {rank:0,penalty:0};
  if(text===needle)return {rank:0,penalty:0};
  if(text.startsWith(needle))return {rank:1,penalty:0};
  if(text.includes(needle))return {rank:2,penalty:0};
  const compact=text.replace(/[\s_.-]+/g,"");
  if(compact.includes(needle))return {rank:3,penalty:compact===needle?0:1};
  const pinyinMatch=pinyinScore(value,needle);
  const initials=textWords(value).map(word=>[...word][0]).join("");
  if(needle.length>=2&&initials.startsWith(needle))return prefer(pinyinMatch,{rank:3,penalty:initials.length-needle.length});
  const chars=[...needle];
  if(chars.length>=2&&chars.length<=64&&!/[\\/:]/.test(needle)){
    let next=0,first=-1,last=-1,position=0;
    for(const character of text){if(character===chars[next]){if(first<0)first=position;last=position;next++;if(next===chars.length)break;}position++;}
    if(next===chars.length)return prefer(pinyinMatch,{rank:4,penalty:last-first+1-chars.length});
  }
  if(/^[\p{L}\p{N}]{4,32}$/u.test(needle)){
    const candidates=[...textWords(value),compact];
    if(candidates.some(word=>/^[\p{L}\p{N}]{3,33}$/u.test(word)&&oneEdit(word,needle)))return prefer(pinyinMatch,{rank:5,penalty:0});
  }
  return pinyinMatch;
}
export function scoreValues(values:string[],query:string):MatchScore|null {
  const needle=foldText(query);
  let best:MatchScore|null=null;
  for(const value of values){const score=scoreText(value,needle);if(score&&(!best||score.rank<best.rank||(score.rank===best.rank&&score.penalty<best.penalty)))best=score;}
  if(best&&best.rank<3)return best;
  const tokens=needle.split(/\s+/).filter(Boolean);
  if(tokens.length<2||tokens.length>8)return best;
  let rank=3,penalty=0;
  for(const token of tokens){const scores=values.map(value=>scoreText(value,token)).filter((score):score is MatchScore=>!!score).sort((a,b)=>a.rank-b.rank||a.penalty-b.penalty);if(!scores.length)return best;rank=Math.max(rank,scores[0].rank);penalty+=scores[0].penalty;}
  return !best||rank<best.rank||(rank===best.rank&&penalty<best.penalty)?{rank,penalty}:best;
}
