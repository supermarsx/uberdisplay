'use strict';
const theme = document.querySelector('#theme');
const root = document.documentElement;
const key = 'uberdisplay-docs-theme';
function applyTheme(value) {
  root.dataset.theme = value;
  const next = value === 'dark' ? 'light' : 'dark';
  // Short visible label so the top bar fits narrow phones; the full action is the accessible name.
  theme.textContent = next === 'light' ? 'Light' : 'Dark';
  theme.setAttribute('aria-label', 'Use ' + next + ' theme');
}
try { applyTheme(localStorage.getItem(key) === 'light' ? 'light' : 'dark'); } catch { applyTheme('dark'); }
theme.hidden = false;
theme.addEventListener('click', () => {
  const value = root.dataset.theme === 'dark' ? 'light' : 'dark';
  applyTheme(value);
  try { localStorage.setItem(key, value); } catch { /* Optional preference */ }
});

const menu = document.querySelector('#menu');
const narrow = matchMedia('(max-width:760px)');
menu.open = !narrow.matches;
narrow.addEventListener('change', () => { menu.open = !narrow.matches; });
const input = document.querySelector('#doc-search');
const results = document.querySelector('#search-results');
const status = document.querySelector('#search-status');
const links = [...document.querySelectorAll('nav a')];
const normalize = (value) => value.toLocaleLowerCase('en').normalize('NFD')
  .replace(/[\u0300-\u036f]/g, '').replace(/[^a-z0-9]+/g, ' ').trim();
const index = [...document.querySelectorAll('.chapter')].map((section) => {
  const title = section.querySelector('h2').textContent;
  const textBlocks = [...section.querySelectorAll('h3,p,li,td,summary')].map((item) => item.textContent.trim());
  return { id: section.id, title, textBlocks, heading: normalize(title), terms: normalize(section.dataset.search),
    body: normalize(textBlocks.join(' ')) };
});
function search() {
  results.replaceChildren();
  const tokens = [...new Set(normalize(input.value).split(' ').filter(Boolean))].slice(0, 12);
  if (!tokens.length) { results.hidden = true; status.textContent = ''; return; }
  const matches = index.map((entry) => {
    const score = tokens.reduce((sum, token) => {
      if (sum < 0) return sum;
      if (entry.heading.includes(token)) return sum + 5;
      if (entry.terms.includes(token)) return sum + 3;
      return entry.body.includes(token) ? sum + 1 : -1;
    }, 0);
    return { entry, score };
  }).filter(({ score }) => score > 0).sort((a, b) => b.score - a.score);
  for (const { entry } of matches) {
    const li = document.createElement('li');
    const link = document.createElement('a');
    link.href = '#' + entry.id;
    link.textContent = entry.title;
    const excerpt = document.createElement('small');
    const passage = entry.textBlocks.find((text) => tokens.every((token) => normalize(text).includes(token))) ||
      entry.textBlocks.find((text) => !['Get started', 'Use UberDisplay', 'Develop'].includes(text)) || '';
    excerpt.textContent = passage.length > 126 ? passage.slice(0, 123) + '…' : passage;
    link.append(excerpt);
    li.append(link);
    results.append(li);
  }
  results.hidden = !matches.length;
  status.textContent = matches.length ? matches.length + (matches.length === 1 ? ' result' : ' results') : 'No results. Try a shorter search.';
}
input.addEventListener('input', search);
input.addEventListener('keydown', (event) => {
  const first = results.querySelector('a');
  if (event.key === 'Escape') { input.value = ''; search(); }
  if (first && event.key === 'Enter') { event.preventDefault(); first.click(); }
  if (first && event.key === 'ArrowDown') { event.preventDefault(); first.focus(); }
});
document.addEventListener('keydown', (event) => {
  const target = event.target;
  const editable = target instanceof HTMLElement && (target.isContentEditable || target.matches('input, textarea, select'));
  if (!event.defaultPrevented && !editable && !event.altKey && !event.ctrlKey && !event.metaKey && event.key === '/') {
    event.preventDefault(); menu.open = true; input.focus();
  }
});
function updateLocation() {
  const active = location.hash;
  for (const link of links) {
    if (link.hash === active) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  }
}
function follow(event) {
  if (event.defaultPrevented || event.button > 0 || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
  const link = event.target.closest('a[href^="#"]');
  if (!link) return;
  const section = document.getElementById(link.hash.slice(1));
  if (!section) return;
  if (narrow.matches) menu.open = false;
  const heading = section.querySelector('h2');
  if (heading) { heading.tabIndex = -1; heading.focus({ preventScroll: true }); }
}
menu.addEventListener('click', follow);
window.addEventListener('hashchange', updateLocation);
updateLocation();
document.querySelector('#search-ui').hidden = false;
