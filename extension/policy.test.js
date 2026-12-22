import test from 'node:test';
import assert from 'node:assert/strict';
import { allowedUrl } from './policy.js';
test('domain rules allow real subdomains, reject lookalikes and userinfo tricks', () => {
  for (const url of ['https://example.com/a','https://learn.example.com/a']) assert.equal(allowedUrl(url,['example.com']),true);
  for (const url of ['https://example.com.evil.test','https://evilexample.com','https://example.com@evil.test']) assert.equal(allowedUrl(url,['example.com']),false);
});
test('page rules enforce origin, path boundary, and optional exact query', () => {
  const rule = ['https://site.test/video/BV123'];
  assert.equal(allowedUrl('https://site.test/video/BV123?p=2#chapter',rule),true);
  assert.equal(allowedUrl('https://site.test/video/BV1234',rule),false);
  assert.equal(allowedUrl('http://site.test/video/BV123',rule),false);
  assert.equal(allowedUrl('https://site.test:999/video/BV123',rule),false);
  assert.equal(allowedUrl('https://site.test/watch?id=2',['https://site.test/watch?id=1']),false);
});
test('directory rules and empty allowlists', () => {
  assert.equal(allowedUrl('https://site.test/course/lesson',['https://site.test/course/']),true);
  assert.equal(allowedUrl('https://site.test/courses/lesson',['https://site.test/course/']),false);
  assert.equal(allowedUrl('https://site.test',[]),false);
  assert.equal(allowedUrl('chrome://settings',[]),true);
  assert.equal(allowedUrl('https://site.test',['%%%']),false);
});
