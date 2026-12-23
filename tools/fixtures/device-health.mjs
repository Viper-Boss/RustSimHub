// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic device_health reply for the browser checks. No device data.
export function deviceHealth(window){
 const fields=['cpu_percent','memory_percent','temperature_c','system_storage_percent','data_storage_percent','wifi_rx_bytes_per_second','wifi_tx_bytes_per_second','mobile_rx_bytes_per_second','mobile_tx_bytes_per_second'];
 const span=(window||0)*60,step=Math.max(60,span/240),points=[];
 for(let age=span-600;age>=30;age-=step){if(age<2400&&age>1500)continue;const t=age/300;points.push([age,20+15*Math.sin(t),55+3*Math.sin(t/3),45+4*Math.cos(t),62,18,4e4+3e4*Math.sin(t*2),9e3,null,null]);}
 return {schema:1,sampled_at:Math.floor(Date.now()/1000),clock_valid:true,uptime_seconds:9000,last_sample_age_seconds:30,firmware_epoch:81,line:7,
  checks:[{id:'cpu',area:'device',level:'ok',reason:'ok',value:21},{id:'memory',area:'device',level:'ok',reason:'ok',value:55},{id:'data_storage',area:'device',level:'warning',reason:'high',value:88},
   {id:'temperature',area:'device',level:'unknown',reason:'unread'},{id:'service',area:'device',level:'critical',reason:'stopped',service:'network_agent'},
   {id:'sim',area:'network',level:'ok',reason:'ok'},{id:'wifi',area:'network',level:'info',reason:'disconnected'},{id:'registration',area:'network',level:'ok',reason:'ok'},{id:'forwarding',area:'delivery',level:'ok',reason:'ok'}],
  notices:[{kind:'delivery',reason:'failed',line:7,value:3,at:1793000000,reference:'41',failure:'connect'},{kind:'delivery',reason:'unknown',line:4,value:1,at:1792000000,reference:'12',failure:null},
   {kind:'missed_call',reason:'unread',line:7,value:2,at:1793000100,reference:null},{kind:'prepaid',reason:'due',line:7,value:9,at:null,reference:'2026-12-31'}],
  notices_unavailable:[],
  trend:window?{window_seconds:span,interval_seconds:60,point_seconds:step,samples:points.length,fields,points,peaks:[35,58,49,62,18,7e4,9e3,null,null],gaps:[[span,span-600],[2400,1500]]}:null};
}
