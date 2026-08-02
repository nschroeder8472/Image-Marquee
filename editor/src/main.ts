import { mount } from 'svelte';

import App from './App.svelte';

const host = document.getElementById('app');
if (!host) {
  throw new Error('index.html has no #app to mount into');
}

export default mount(App, { target: host });
