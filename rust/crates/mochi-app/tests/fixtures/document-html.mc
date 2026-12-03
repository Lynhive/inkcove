# 滑动窗口

数组为 `[2, 1, 3, 2, 4]`，目标是找出和至少为 `7` 的最短连续子数组。右端扩张，满足条件后再收缩左端。

```mochi-interactive
<!doctype html>
<html lang="zh"><head>
<meta name="mochi-interactive" content="height=280">
<title>窗口如何移动</title>
</head><body>
<canvas id="view" width="640" height="130"></canvas>
<div><button id="step">下一步</button><button id="reset">重置</button></div>
<p id="status"></p>
<script>
const values = [2,1,3,2,4], canvas = document.getElementById('view'), ctx = canvas.getContext('2d');
const frames = [[0,0,2,0],[0,1,3,0],[0,2,6,0],[0,3,8,4],[1,3,6,4],[1,4,10,4],[2,4,9,3],[3,4,6,3]];
let index = 0;
function render() {
  const [left,right,sum,best] = frames[index];
  ctx.clearRect(0,0,640,130);
  values.forEach((value,i)=>{
    ctx.fillStyle = i >= left && i <= right ? '#2563eb' : '#e2e8f0';
    ctx.fillRect(12+i*124,12,112,64);
    ctx.fillStyle = i >= left && i <= right ? '#ffffff' : '#334155';
    ctx.font = '26px sans-serif'; ctx.textAlign = 'center';
    ctx.fillText(String(value),68+i*124,54);
    ctx.font = '14px sans-serif'; ctx.fillStyle='#475569';
    ctx.fillText(String(i),68+i*124,106);
  });
  document.getElementById('status').textContent = '窗口和 '+sum+' / 目标 7 · 最短长度 '+(best || '—');
  document.getElementById('step').disabled = index === frames.length-1;
}
document.getElementById('step').onclick = ()=>{if(index<frames.length-1)index++;render();};
document.getElementById('reset').onclick = ()=>{index=0;render();};
render();
</script></body></html>
```

每个元素最多进入和离开窗口各一次，时间复杂度为 **O(n)**。这里数组元素均为正数，满足窗口和随边界移动的单调性。
