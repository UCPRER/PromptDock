<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { ArrowDownToLine, ArrowUpFromLine, Cloud, RefreshCw, X } from 'lucide-vue-next';
import * as bridge from './bridge';
import type { AppData, SyncMode, WebDavConfig } from './types';
const props=defineProps<{disabled:boolean}>();
const emit=defineEmits<{close:[];busy:[value:boolean];download:[value:AppData];importFile:[];exportFile:[]}>();
const saved=ref<WebDavConfig>({url:'',username:'',hasPassword:false});
const draft=reactive({url:'',username:'',password:''});
const clearPassword=ref(false);const working=ref(false);const ready=ref(false);
const message=ref('');const failed=ref(false);const confirmUpload=ref(false);
const dirty=computed(()=>draft.url!==saved.value.url||draft.username!==saved.value.username||!!draft.password||clearPassword.value);
const canConnect=computed(()=>bridge.native&&ready.value&&!working.value&&!props.disabled&&!dirty.value&&!!saved.value.url);
function report(error:unknown){message.value=error instanceof Error?error.message:String(error);failed.value=true;}
async function perform(task:()=>Promise<void>){working.value=true;emit('busy',true);message.value='';failed.value=false;try{await task();}catch(error){report(error);}finally{working.value=false;emit('busy',false);}}
async function save(){await perform(async()=>{saved.value=await bridge.saveWebDavConfig({url:draft.url,username:draft.username,password:clearPassword.value?'':draft.password||null});Object.assign(draft,{url:saved.value.url,username:saved.value.username,password:''});clearPassword.value=false;message.value='连接设置已保存。';});}
async function run(mode:SyncMode){confirmUpload.value=false;let downloaded:AppData|null=null;await perform(async()=>{const result=await bridge.runWebDav(mode);message.value=result.message;downloaded=result.data;});if(downloaded)emit('download',downloaded);}
onMounted(()=>{void perform(async()=>{saved.value=await bridge.getWebDavConfig();Object.assign(draft,{url:saved.value.url,username:saved.value.username});}).finally(()=>ready.value=true);});
</script>
<template>
  <div class="modal-backdrop" @mousedown.self="!working&&emit('close')">
    <section class="modal sync-modal" role="dialog" aria-modal="true" aria-labelledby="sync-heading" :aria-busy="working">
      <div class="modal-heading"><div><div class="eyebrow">SYNC & BACKUP</div><h2 id="sync-heading">同步与备份</h2></div><button class="icon-button" aria-label="关闭同步与备份" :disabled="working" @click="emit('close')"><X :size="20" /></button></div>
      <section class="sync-section" aria-labelledby="backup-heading">
        <h3 id="backup-heading">本地配置文件</h3><p>备份包含全部提示词、类别和偏好设置。导入时可合并或替换，兼容旧版 JSON 文件。WebDAV 账号和密码单独保存在本机，不包含在备份中。</p>
        <div class="sync-actions"><button class="button secondary" :disabled="working||props.disabled" @click="emit('exportFile')"><ArrowUpFromLine :size="15" />导出配置文件</button><button class="button secondary" :disabled="working||props.disabled" @click="emit('importFile')"><ArrowDownToLine :size="15" />导入配置文件</button></div>
      </section>
      <section class="sync-section" aria-labelledby="webdav-heading">
        <h3 id="webdav-heading"><Cloud :size="18" />WebDAV 同步</h3>
        <p v-if="!bridge.native" class="notice-box">WebDAV 同步需使用桌面版；浏览器预览可使用配置文件备份。</p>
        <form @submit.prevent="save">
          <label for="webdav-url">远端配置文件地址</label><input id="webdav-url" v-model="draft.url" type="url" required maxlength="4096" :disabled="!bridge.native||working||!ready" placeholder="https://example.com/dav/PromptDock.json">
          <small class="field-hint">填写完整文件地址；父目录需提前创建。建议使用 HTTPS。</small>
          <label for="webdav-user">用户名</label><input id="webdav-user" v-model="draft.username" maxlength="1024" autocomplete="off" :disabled="!bridge.native||working||!ready">
          <label for="webdav-password">密码 / 应用专用密码</label><input id="webdav-password" v-model="draft.password" type="password" maxlength="8192" autocomplete="new-password" :disabled="!bridge.native||working||!ready||clearPassword" :placeholder="saved.hasPassword?'已保存，留空保持原密码':'输入密码；匿名访问可留空'">
          <small class="field-hint">{{ bridge.isMac ? '密码保存在 macOS 钥匙串中，仅当前用户可读取。更换地址或用户名后需重新输入密码。' : '密码使用 Windows 加密，仅当前 Windows 用户可解密。更换地址或用户名后需重新输入密码。' }}</small>
          <label v-if="saved.hasPassword" class="checkbox-label sync-clear"><input v-model="clearPassword" type="checkbox" :disabled="working">清除已保存密码</label>
          <div class="sync-actions"><button class="button secondary" type="submit" :disabled="!bridge.native||!ready||working||props.disabled">保存连接设置</button><button class="button secondary" type="button" :disabled="!canConnect" @click="run('test')">测试连接</button></div>
        </form>
        <p v-if="dirty" class="sync-hint">连接设置有改动，请先保存再同步。</p>
        <p class="sync-hint">双向合并保留两端条目，相同 ID 使用较新的修改，并保留本机偏好。删除不会通过合并传播；要同步删除结果，请使用上传覆盖或下载后替换。</p>
        <div class="sync-actions"><button class="button primary" :disabled="!canConnect" @click="run('sync')"><RefreshCw :size="15" :class="{spin:working}" />双向合并同步</button><button class="button secondary" :disabled="!canConnect" @click="run('download')">下载配置</button><button class="button secondary" :disabled="!canConnect" @click="confirmUpload=true">上传覆盖</button></div>
        <div v-if="confirmUpload" class="sync-confirm" role="alert"><p>上传会用本机提示词、类别和偏好设置替换远端文件。其他设备的独有内容可能被覆盖。</p><div class="sync-actions"><button class="button secondary" :disabled="working" @click="confirmUpload=false">取消上传</button><button class="button primary" :disabled="!canConnect" @click="run('upload')">确认上传覆盖</button></div></div>
      </section>
      <p v-if="working" class="sync-hint" role="status">正在处理，请稍候…</p><p v-if="message" class="sync-message" :class="{error:failed}" :role="failed?'alert':'status'">{{ message }}</p>
    </section>
  </div>
</template>
