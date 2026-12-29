// SPDX-License-Identifier: AGPL-3.0-only
export const byId = id => document.getElementById(id);

export function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function glyph(name) {
  const ns = 'http://www.w3.org/2000/svg';
  const icon = document.createElementNS(ns, 'svg');
  icon.setAttribute('class', 'i');
  icon.setAttribute('aria-hidden','true');
  const use = document.createElementNS(ns, 'use');
  use.setAttribute('href', '#i-'+name);
  icon.append(use);
  return icon;
}

export function action(label, click, icon, className='button secondary') {
  const button = element('button', className);
  button.type = 'button';
  if (icon) button.append(glyph(icon));
  button.append(element('span','',label));
  button.addEventListener('click', click);
  return button;
}

export function avatar(label) {
  const numeric = /^[+\d]/.test(label);
  const value = numeric ? label.slice(-2) : Array.from(label)[0] || '·';
  const node = element('span', 'desk-avatar', value);
  node.setAttribute('aria-hidden', 'true');
  node.dataset.color = String((value.codePointAt(0) + label.length) % 4);
  return node;
}
