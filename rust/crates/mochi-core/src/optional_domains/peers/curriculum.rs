//! 学习进度、章节笔记与伙伴知识库同步。
//! 为「计算机 408 考研搭子」等学习型角色提供：
//! 1. 记录 408 四科的 28 个章节节点，按学习进度生成知识范围提示。
//! 2. 初始化知识库看板和起步笔记。若已填写目标院校并开启联网搜索，保存该校 408 考情摘要。
//! 3. 按跨过的日历天数补算学习进度，生成章节笔记并发送文件卡片。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{Local, NaiveDate};

use crate::ai::models::{AiCompletionRequest, AiMessage};
use crate::settings::SettingsService;

use super::models::*;
use super::pipeline::{build_peer_ai_service, resolve_agent_provider};
use super::prosody;
use super::store::PeerStore;
use super::tools;

pub struct SyllabusNode {
    pub folder: &'static str,
    pub code: &'static str,
    pub title: &'static str,
    pub core_pitfalls: &'static str,
    pub exam_rigor_spec: &'static str,
}

pub const SYLLABUS_408: &[SyllabusNode] = &[
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-01",
        title: "绪论与算法时空复杂度分析",
        core_pitfalls: "嵌套循环依赖外层变量时的级数求和、倍增外层配线性内层实为 O(n) 而非 O(nlogn)、递归主定理 Master Theorem 与递归栈空间复杂度",
        exam_rigor_spec: "1) 常见函数的增长速度从慢到快依次为 1、log n、n^c、n、n log n、n²、2^n、n!、n^n，其中 c 是满足 0 < c < 1 的常数；\
            2) 真题高频依赖循环求和对比：外层 i 从 1 开始，每次翻倍，直到超过 n；内层每轮执行 i 次。n 为 2 的幂时总次数是 2n−1。对一般的正整数 n，总次数至少为 n 且小于 2n，因此是 Θ(n)；外层 i=1..n 内层 j+=i 调和级数 n(1+1/2+...+1/n) 为 O(nlogn)；条件循环 k=k+i 累加至 n 解 m(m+1)/2>=n 得 O(sqrt(n))；\
            3) 递归方程两把刀：展开迭代法 + 主定理 T(n)=aT(n/b)+f(n) 比较 n^(log_b a) 与 f(n) 三种情形（注意相差非多项式阶如 nlogn 时不能直接套情形3，须展开求树高）；\
            4) 空间复杂度陷阱：原地工作 O(1) 指辅助变量与输入规模 n 无关；递归算法空间复杂度 = 单层帧空间 × 最大调用栈深度（如快排最优 O(logn) 最坏 O(n)，斐波那契朴素递归栈深 O(n) 而非 O(2^n)）。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-02",
        title: "线性表（顺序表与单双循环链表手撕）",
        core_pitfalls: "顺序表插入 n/2 与删除 (n-1)/2 平均移动次数、带头结点 vs 不带头结点判空与首元特判、单双链表插删断链先后顺序、408第41题双指针/头插逆置手撕模板",
        exam_rigor_spec: "1) 顺序表精确计数：表长 n 插入共有 n+1 个等概位置，平均移动 n/2；删除共有 n 个等概位置，平均移动 (n-1)/2；\
            2) 带头结点 vs 不带头结点全维对比表：判空（L->next==NULL vs L==NULL）、头插是否改头指针 L、循环单链表判空与判表尾（p->next==L）及仅设尾指针 rear 时访问表头 rear->next->next 与表尾均 O(1) 的优势；\
            3) 指针防断链铁律：单链表后插 s->next=p->next; p->next=s；给定结点 *p 前插 O(1) 偷天换日法（后插新结点再交换 data）及删除 *p 自身的尾结点退化陷阱（p->next==NULL 时必须从头遍历！）；双链表后插先挂新结点 s 的前驱后继，再改 p->next->prior，最后改 p->next；\
            4) 408 第 41 题必背手撕 C 代码模板：头插法原地逆置 O(n)/O(1)、快慢指针找中点/判环入口、前后双指针一次遍历找倒数第 k 个结点、有序链表原地归并。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-03",
        title: "栈、队列与特殊矩阵压缩存储",
        core_pitfalls: "循环队列指针两种指向约定与三种判满方案（无牺牲满队取模得0陷阱）、卡特兰数与受限栈/双端队列合法出栈序列、对称矩阵行优先存上三角 i(2n-i-1)/2+j 与三对角正反双向换算",
        exam_rigor_spec: "1) 顺序栈与共享栈：严分 top=-1（指栈顶：入栈 S[++top]=x，出栈 S[top--]）与 top=0（指下一空位：入栈 S[top++]=x，出栈 S[--top]）；共享栈 top0=-1, top1=MaxSize，栈满唯一条件 top0+1==top1；\
            2) 栈混洗与表达式求值：n 个元素合法出栈序列总数卡特兰数 C_n = C(2n,n)/(n+1)，混洗禁型（若按 1..n 入栈，任一已出栈大数 x 之后出栈的所有小于 x 的数必严格递减，禁 3-1-2 型）及栈容量限为 m 时的模拟筛法；中缀转后缀与双栈求值（同级左结合先弹栈，弹出两操作数先得右操作数 b 后得左操作数 a 计算 a op b！）；\
            3) 循环队列两套指针约定×三套判满对比表：【约定A（王道默认）】front 指队头、rear 指队尾下一空位 → 入队 Q[rear]=x; rear=(rear+1)%MaxSize，牺牲1单元判空 front==rear、判满 (rear+1)%MaxSize==front、队长 (rear-front+MaxSize)%MaxSize、最多存 MaxSize-1 个；若附设 size 或 tag 则不牺牲单元可存满 MaxSize 个，但满队时 front==rear，此时 (rear-front+MaxSize)%MaxSize 算出来等于 0（绝不能直接当队长用！）；【约定B】front 指队头、rear 指队尾元素本身 → 初始 front=0, rear=MaxSize-1，入队先 rear=(rear+1)%MaxSize 再存 Q[rear]=x，注意单元素时 front==rear 不是空！链式队列单元素出队后若 front->next==NULL 必须重置 rear=front 防野指针；输入受限 vs 输出受限双端队列序列排除法；\
            4) 特殊矩阵压缩寻址推导方法（前序完整行/列元素总数 + 当前行/列内偏移 + 数组起始下界 B_base）：\
               - 对称矩阵 n×n（0-based 矩阵存 B[0..]）：行优先存下三角(i>=j) k = i(i+1)/2 + j（i<j 时互换 i,j）；**行优先存上三角(i<=j) 前 i 行共 n+(n-1)+...+(n-i+1)=i(2n-i+1)/2，加行内偏移 (j-i) 得 k = i(2n-i-1)/2 + j**（严禁误写成列优先存上三角的 j(j+1)/2 + i！必用 4×4 中 a[0][2]->k=2 现场验算！）；\
               - 三角矩阵：多 1 个末位单元 B[n(n+1)/2] 存常数 c，访存必须先 if 分流；\
               - 三对角矩阵(|i-j|<=1，共 3n-2 个)：0-based 存 B[0..] 正推 k = 2i + j（i=0 也成立：a[0][0]->0, a[0][1]->1, a[1][0]->2, a[n-1][n-1]->3n-3 ✔），**逆推已知 k 求行列：i = (k + 1) / 3（整除），j = k - 2i**；若题给 1-based 矩阵 A[1..n][1..n] 存 B[0..] 则令 i'=i-1, j'=j-1 代入得 k = 2i + j - 3（若存 B[1..] 则 k = 2i + j - 2），必须分清矩阵下界与一维数组下界四象限；\
               - 稀疏矩阵：三元组表快速转置 num[col] 统计列频次 + cpot[col]=cpot[col-1]+num[col-1] O(nu+tu) 定位，及十字链表行列双链结构。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-04",
        title: "串与 KMP 模式匹配（next 与 nextval）",
        core_pitfalls: "手算 next 数组编号从 0 还是从 1 开始的题干陷阱、失配跳转公式差异、nextval 一路回溯消去连续相等字符",
        exam_rigor_spec: "主串长 n 模式串长 m：朴素匹配最坏 O(nm) vs KMP O(n+m)；0-based（next[0]=-1, next[1]=0）与 1-based（next[1]=0, next[2]=1，即 0-based 整体 +1）双表对照与手算前缀最长真公共前后缀；nextval 递推铁律：若 P[j]==P[next[j]] 则 nextval[j]=nextval[next[j]] 否则等于 next[j]（从左往右递推一步到位）。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-05",
        title: "树与二叉树（遍历、线索化、哈夫曼与并查集）",
        core_pitfalls: "n0=n2+1 与度算边数 n-1、后序非递归栈内恰好为全部祖先、中序/后序线索二叉树找前驱后继盲区、哈夫曼 WPL 与 k 叉虚结点补齐、并查集路径压缩与按秩合并",
        exam_rigor_spec: "树边数 E=N-1=Σi*n_i；先序+后序无法唯一确定二叉树（当且仅当存在度为1结点时有 2^(n1) 种形态）；后序非递归栈顶至栈底必为当前结点直系祖先链（求 LCA 神器）；后序线索树找后继若无右标志则需父指针（非根右孩子或无右兄弟左孩子其后继为父，有右兄弟左孩子需进右兄弟找首个后序结点）；m叉哈夫曼树补虚结点数 (m-1)-(n-1)%(m-1) mod (m-1)；并查集负数根存 -size/rank + Find 路径压缩手撕代码。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-06",
        title: "图论上（存储结构、BFS/DFS 与最小生成树）",
        core_pitfalls: "邻接表边结点数 E vs 2E、连通分量与生成森林树边数 V-k、Prim O(V^2) 稠密图 vs Kruskal O(ElogE) 稀疏图及 MST 唯一性判据",
        exam_rigor_spec: "邻接矩阵空间 O(V^2) 适合稠密图，邻接表空间 O(V+E)/O(V+2E)；无权图 BFS 单源最短路性质；DFS/BFS 调用次数等于无向图连通分量数（有向图不一定！）；MST 唯一性陷阱：权值互异必唯一，权值有重复时 MST 可能唯一也可能不唯一（看等权边是否构成同环可替换边）。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-07",
        title: "图论下（最短路径、拓扑排序与关键路径 AOE）",
        core_pitfalls: "Dijkstra 贪心失效负权边反例、Floyd 三重循环 k 必须在最外层、AOE 网缩短工期必须同时压缩所有并行关键路径",
        exam_rigor_spec: "Dijkstra O(V^2)/堆优 O((V+E)logV) 禁负权边反例；Floyd 允许负权边禁负权回路；拓扑排序入度栈 vs 逆拓扑 DFS 出栈序；AOE 四参手算 ve(正拓扑取 max)、vl(逆拓扑取 min)、e(i)=ve(j)、l(i)=vl(k)-w 及关键活动 d=l-e=0 缩工期下限陷阱。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-08",
        title: "查找（折半判定树、B树/B+树、红黑树与散列）",
        core_pitfalls: "折半判定树向上/向下取整形态一致性、m阶B树关键字上下限 [ceil(m/2)-1, m-1] 与分裂合并、红黑树黑高性质、开放定址法逻辑删除对查找失败 ASL 分母的陷阱",
        exam_rigor_spec: "折半判定树必为平衡树且全树统一左少右多或左多右少，失败结点 n+1 个；m阶B树 n 个关键字含 n+1 个失败叶结点（高度上限 log_{ceil(m/2)}((n+1)/2)+1）；红黑树「左根右、根叶黑、不红红、黑路同」最少/最多结点推算；散列表查找失败 ASL 分母是散列函数模数 p（而非表长 m！）。",
    },
    SyllabusNode {
        folder: "01-数据结构",
        code: "DS-09",
        title: "排序（快排/堆排/归并/基数排序对比）",
        core_pitfalls: "快排空间最坏 O(n) 最优 O(logn)、建初堆 O(n) vs 堆排 O(nlogn) 插入删除比较次数、各算法稳定性与每趟能否归位最终位置总表",
        exam_rigor_spec: "九大排序时空/稳定性/有序敏感性全维对比表；单趟能确定全局最终位置的排序（快排枢轴、简单选择、堆排、冒泡）vs 不能（直接插入、希尔、二路归并、基数）；外部排序败者树 k 路归并比较次数与最佳归并树虚段补齐。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-01",
        title: "计算机系统层次与性能指标（CPI/主频/基准程序）",
        core_pitfalls: "CPU 时间 = IC × CPI / f、MIPS 在不同指令集间失效陷阱、Amdahl 定律仅加速局部时的极限封顶",
        exam_rigor_spec: "机器字长/指令字长/存储字长辨析；T_cpu = IC * CPI * T_clk = IC * CPI / f；MIPS = f / (CPI * 10^6)；Amdahl 加速比 S = 1 / ((1-α) + α/k) 与单位换算（存储容量 2^10/2^20/2^30 vs 带宽速率 10^3/10^6/10^9）。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-02",
        title: "数据的表示和运算（补码溢出、乘法器与 IEEE754 浮点）",
        core_pitfalls: "无符号 CF=Sub⊕Cout vs 补码 OF=Cn⊕Cn-1 硬件判溢、C 语言无符号与有符号混算隐式强转、IEEE754 偏置 127 隐藏位 1.M 与非规格化阶码 -126",
        exam_rigor_spec: "ALU 四标志 ZF/SF/OF/CF 逻辑电路式；移位运算算术右移补符号位 vs 逻辑移位补0；IEEE754 float(1+8+23) 真值 (-1)^s * 1.M * 2^(E-127)，最小正规格化数 2^-126，全0阶码非规格化数 (-1)^s * 0.M * 2^-126；浮点加减五步（对阶小向大看齐、尾数加减、规格化、舍入、判阶码溢出）及 int->float 丢精度 vs int->double 无损。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-03",
        title: "存储系统上（SRAM/DRAM 刷新与主存字位扩展）",
        core_pitfalls: "DRAM 行列地址线分时复用减半而 SRAM 不复用、按行刷新与分散/集中/异步刷新死区计算、字位同时扩展译码片选连接与低位交叉多体并行度",
        exam_rigor_spec: "DRAM 刷新仅取决于行数与刷新周期（常见 2ms），异步刷新将刷新均摊到每行间隔消除连续死区但总刷新周期数不变；芯片引脚数 = 地址线(DRAM复用减半) + 数据线 + 片选CS + 读写控制(DRAM含RAS/CAS)；低位交叉 m 体轮流启动条件 m >= T/r 连续读 n 字耗时 T + (n-1)r。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-04",
        title: "存储系统下（Cache 组相联映射与 TLB+页表虚存全链路）",
        core_pitfalls: "Cache 总硬件容量=行数×(Valid+Dirty+LRU位+Tag位+数据块位)、写回法必配 Dirty 位、TLB/页表/Cache 三者命中缺失 8 种组合合法性",
        exam_rigor_spec: "主存地址切分 Tag | Set(Index) | Offset；直接映射/全相联/k路组相联 Tag 位数与 LRU 位数 log2(k) 精确计算；写穿(配写缓冲) vs 写回(1bit脏位)；VA->TLB->PageTable->PA->Cache 全链路：页表缺失(缺页)则 TLB 与 Cache 必不可能命中！TLB 缺失但页表命中只访主存不访磁盘。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-05",
        title: "指令系统（寻址方式、偏移量补码扩展与 CISC/RISC）",
        core_pitfalls: "PC 相对寻址跳转目标 = (PC已自增后下条指令地址) + 偏移量×按字或按字节步长、大端 MSB 在低地址 vs 小端 LSB 在低地址、x86/RISC-V 机器码反推",
        exam_rigor_spec: "扩展操作码留码原则；立即/直接/间接/寄存器/基址/变址/相对寻址有效地址 EA 公式表；分支指令偏移量补码反算（务必先算 PC+指令长度 再加偏移！）；大端小端多字节排布画格法。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-06",
        title: "中央处理器上（数据通路控制信号与微程序控制器）",
        core_pitfalls: "汇编程序员可见寄存器(GPR/PC/PSW/SP) vs 透明寄存器(MAR/MDR/IR/暂存器)、单总线通路同拍冲突限制、微指令互斥微命令分组编码(留全0表示NOP！)",
        exam_rigor_spec: "取指/间址/执行/中断周期微操作序列；互斥微命令组含 k 个信号需 ceil(log2(k+1)) 位（必须加 1 个不发信号状态！）；水平型 vs 垂直型微指令、下地址字段法 vs 指令操作码映射法控制存储器 CM 容量计算。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-07",
        title: "中央处理器下（五段流水线数据/结构/控制冒险与异常中断）",
        core_pitfalls: "IF/ID/EX/MEM/WB 五段流水时空图、Load-Use 冒险即便有 Forwarding 仍须阻塞 1 拍、Fault 返回当前指令重新执行 vs Trap/外部中断返回下一条指令",
        exam_rigor_spec: "RAW 数据冒险无转发需堵几拍（ID读WB后半拍写可省1拍）vs 有 EX->EX / MEM->EX 旁路转发后仅 Load-Use 需 1 个 stall；异常分类表（故障 Fault 如缺页/除零、自陷 Trap 如系统调用/断点、终止 Abort）断点保存 PC 还是 PC+4 铁律。",
    },
    SyllabusNode {
        folder: "02-计算机组成原理",
        code: "CO-08",
        title: "总线与输入输出系统（中断屏蔽字与 DMA 周期挪用）",
        core_pitfalls: "总线带宽=工作频率×宽度/每周期拍数、硬件排队器定响应优先级 vs 中断屏蔽字定处理优先级（屏蔽自身防重入置1！）、程序中断 vs DMA CPU 耗时占比",
        exam_rigor_spec: "多重中断屏蔽字矩阵填写（能打断我置0，不能打断我及我自己置1）与中断嵌套波形图手绘；DMA 方式仅在预处理与一整块传完后的后处理发中断，传送期间挪用存取周期不改 CPU 现场。",
    },
    SyllabusNode {
        folder: "03-操作系统",
        code: "OS-01",
        title: "操作系统内核特征、系统调用与异常中断切换",
        core_pitfalls: "用户态进入核心态唯一入口是中断/异常、访管指令 trap 本身非特权指令而 I/O/置时钟/清内存/改PSW 为特权指令、系统调用传参与现场保存位置",
        exam_rigor_spec: "特权指令 vs 非特权指令判别清单；系统调用全流程（用户态压参→执行 trap/syscall 陷入→硬件切核心态栈与PC→内核分发执行→iret 回用户态）。",
    },
    SyllabusNode {
        folder: "03-操作系统",
        code: "OS-02",
        title: "进程线程模型与处理机调度算法",
        core_pitfalls: "五状态转换图（阻塞→就绪绝不可直跳运行！运行→阻塞是主动行为）、同进程线程共享地址空间/打开文件但独享栈与PC、周转时间与抢占式 SRTF/时间片轮转甘特图",
        exam_rigor_spec: "用户级线程 ULT vs 内核级线程 KLT 阻塞连坐效应；FCFS/SJF(SRTF)/HRRN/RR/多级反馈队列甘特图边界（同一时刻到达新进程与时间片到期的入队先后题设规则）。",
    },
    SyllabusNode {
        folder: "03-操作系统",
        code: "OS-03",
        title: "同步互斥 PV 大题模板与死锁银行家算法",
        core_pitfalls: "连续 P 操作必先 P 资源信号量再 P 互斥 mutex（颠倒必死锁）、多类缓冲区前驱图逐边设信号量、安全状态必无死锁但不安全状态未必已死锁",
        exam_rigor_spec: "408 PV 大题四大母模板（多生产者多消费者奇偶分流、读者写者写优先、哲学家防死锁、DAG 前驱同步）；死锁四必要条件与资源分配图化简、银行家 Need=Max-Allocation 合法性与安全性检查全表。",
    },
    SyllabusNode {
        folder: "03-操作系统",
        code: "OS-04",
        title: "内存管理（多级页表划分、缺页中断与 Clock 改进置换）",
        core_pitfalls: "顶级页表项不超一页约束反推页表级数、有效访问时间 EAT 含 TLB 命中/未命中与缺页处理公式、改进型 Clock (A,M) 四轮扫描哪轮改访问位 A",
        exam_rigor_spec: "多级页表 VA 位宽切分（页内偏移 log2(PageSize)，每级页号 log2(PageSize/PTE_Size)）；Belady 异常仅 FIFO 存在；改进型 Clock 四轮：(1)找(0,0)不改A → (2)找(0,1)并将途经A置0 → (3)再找(0,0)不改A → (4)找(0,1)；驻留集与抖动。",
    },
    SyllabusNode {
        folder: "03-操作系统",
        code: "OS-05",
        title: "文件系统（混合索引 inode 最大文件计算与磁盘调度）",
        core_pitfalls: "目录项瘦身(文件名+inode号)大幅减少路径解析读盘次数、混合索引直接块+一级/二级/三级间接块最大文件尺寸、位示图行列号与盘块号 0/1 起始换算、SCAN vs C-SCAN vs LOOK 磁头折返点",
        exam_rigor_spec: "打开文件表两级结构（系统级存 inode/引用计数，进程级存 fd/读写偏移指针）；混合索引寻址某偏移字节需读盘次数计算（注意 inode 是否已在内存！）；SSTF/SCAN(撞柱面端头)/LOOK(到最远请求即折返)/C-SCAN 磁道移动总数对比。",
    },
    SyllabusNode {
        folder: "04-计算机网络",
        code: "CN-01",
        title: "体系结构分层封装与物理层（奈氏准则/香农公式）",
        core_pitfalls: "奈氏 2Wlog2(V) 与香农 Wlog2(1+S/N) 双重封顶取 min 且 dB 转真值 S/N=10^(dB/10)、发送时延(L/R)与传播时延(d/v)及分组交换流水线总时延",
        exam_rigor_spec: "OSI/TCP-IP 五层 PDU 封装开销计算；信噪比 30dB -> S/N=1000 速算；电路交换 vs 报文交换 vs k 跳分组交换无差错总耗时公式。",
    },
    SyllabusNode {
        folder: "04-计算机网络",
        code: "CN-02",
        title: "数据链路层（GBN/SR 滑动窗口、CSMA/CD 与交换机自学习）",
        core_pitfalls: "n 比特序号窗口约束（停等=1、GBN 发送<=2^n-1、SR 发送+接收<=2^n 常取 2^(n-1)）、信道利用率 U=(k*T_frame)/(T_frame+RTT)、CSMA/CD 最短帧长 L_min=2τR 与二进制指数退避、交换机转发表自学习与泛洪",
        exam_rigor_spec: "零比特填充 vs 字节填充；GBN 累积确认 vs SR 逐帧确认；争用期 2τ 以太网 64B 最短帧推导及重传退避 r∈[0, 2^min(k,10)-1]；集线器/交换机/路由器隔离冲突域与广播域对比表。",
    },
    SyllabusNode {
        folder: "04-计算机网络",
        code: "CN-03",
        title: "网络层上（IPv4 分片偏移、CIDR 路由聚合与 ARP/ICMP）",
        core_pitfalls: "IP 首部 20B 固定开销+片偏移以 8B 为单位（非末片数据载荷必取 <=MTU-20 的最大 8 倍数！）+DF/MF 标志、最长前缀匹配与默认路由 0.0.0.0/0、跨网段每跳 MAC 变而 IP 不变（过 NAT 时源 IP+端口才变）",
        exam_rigor_spec: "IPv4 分片大题四列手算表（总长、MF、DF、片偏移=前序载荷字节/8）；CIDR 超网聚合最长公共前缀与子网可用主机数 2^h-2；同网段直投 ARP 广播请求单播响应 vs 跨网段 ARP 查默认网关 MAC。",
    },
    SyllabusNode {
        folder: "04-计算机网络",
        code: "CN-04",
        title: "网络层下（RIP 坏消息慢、OSPF 链路状态与 BGP）",
        core_pitfalls: "RIP(UDP 520, 跳数16不可达, 仅和相邻路由器换全表)距离向量更新算法、OSPF(IP 协议号89, 洪泛 LSA 构建全网一致拓扑跑 Dijkstra)、BGP(TCP 179, AS 间路径向量选好路而非最短路)",
        exam_rigor_spec: "RIP 距离向量表收到相邻 X 发来报文后的三步更新规则（下一跳先改 X、跳数+1、同目的比新旧与同下一跳强制刷新！）；RIP vs OSPF vs BGP 封装协议/范围/算法全对比表。",
    },
    SyllabusNode {
        folder: "04-计算机网络",
        code: "CN-05",
        title: "传输层（TCP 三次握手四次挥手、序号确认与拥塞控制）",
        core_pitfalls: "SYN 与 FIN 无数据但各耗 1 个序号而纯 ACK 不耗序号、rwnd 与 cwnd 取 min 定发送上限、超时重传 cwnd=1 慢开始 vs 3 冗余 ACK 快恢复 cwnd=ssthresh=原cwnd/2 直接拥塞避免线性+1",
        exam_rigor_spec: "三次握手防历史失效连接请求与四次挥手 TIME_WAIT=2MSL 两大理由；序号 seq 与累积确认 ack 往返报文段推算；慢开始+拥塞避免+快重传+快恢复逐 RTT 折线手算表（盯死 ssthresh 减半取整与下一轮是翻倍还是 +1！）。",
    },
    SyllabusNode {
        folder: "05-错题与避坑本",
        code: "CN-06",
        title: "应用层（DNS/HTTP/HTTPS）与 408 历年真题跨科串联总复盘",
        core_pitfalls: "DNS 递归 vs 迭代查询报文数、HTTP/1.0 非持续(2RTT+文件) vs HTTP/1.1 持续非流水/流水线耗时计算、FTP 控制21/数据20端口、浏览器敲 URL 全栈跨四科穿刺",
        exam_rigor_spec: "DNS 本地域名服务器递归/根顶级权威迭代耗时；HTTP/HTTPS 握手 RTT 叠加公式；408 压轴跨科全链路（进程调用 socket → 缺页/TLB/Cache → DNS 解析 → ARP 查网关 MAC → TCP 握手与拥塞窗口 → IP 分片路由 → 网卡 DMA 中断唤醒）。",
    },
];

pub fn parse_start_node_from_condition(text: &str) -> usize {
    let t = text.to_lowercase();
    if t.contains("二轮") || t.contains("真题") {
        27
    } else if t.contains("网络") || t.contains("tcp") || t.contains("计网") {
        22
    } else if t.contains("操作系统") || t.contains("os") || t.contains("进程") {
        17
    } else if t.contains("组成") || t.contains("计组") || t.contains("ieee") {
        9
    } else if t.contains("树") || t.contains("图") {
        4
    } else {
        0
    }
}

pub fn build_initial_study_state(
    agent: &PeerAgent,
    initial_conditions: &[InitialConditionEntry],
    peer_library_name: String,
    peer_library_path: PathBuf,
) -> AutonomousStudyState {
    let find_val = |kw: &str| -> String {
        initial_conditions
            .iter()
            .find(|c| c.label.contains(kw))
            .map(|c| c.value.trim().to_owned())
            .unwrap_or_default()
    };

    let progress_raw = find_val("起始进度");
    let school_raw = {
        let s = find_val("目标院校");
        if s.is_empty() {
            find_val("目标")
        } else {
            s
        }
    };
    let profile_raw = {
        let p = find_val("底子");
        if p.is_empty() {
            find_val("基础")
        } else {
            p
        }
    };
    let pace_raw = find_val("节奏");

    let start_idx = parse_start_node_from_condition(&progress_raw);
    let daily_pace = if pace_raw.contains("2节") || pace_raw.contains("高压") {
        2
    } else {
        1
    };
    let today = Local::now().format("%Y-%m-%d").to_string();
    let cur_node = &SYLLABUS_408[start_idx.min(SYLLABUS_408.len() - 1)];

    AutonomousStudyState {
        enabled: true,
        subject_domain: if agent.role_tag.contains("408") || !progress_raw.is_empty() {
            "cs408".into()
        } else {
            "general".into()
        },
        peer_library_name,
        peer_library_path: peer_library_path.to_string_lossy().to_string(),
        target_school: school_raw,
        target_intel_summary: String::new(),
        peer_profile: profile_raw,
        daily_nodes_pace: daily_pace,
        start_node_index: start_idx,
        current_node_index: start_idx,
        last_study_date: today,
        today_plan_note: format!("今日主攻：{} {}", cur_node.code, cur_node.title),
        completed_notes: Vec::new(),
    }
}

/// 根据当前 408 学习进度生成提示，列出已学章节和知识范围。
pub fn cognitive_horizon_prompt(study: &AutonomousStudyState) -> String {
    if !study.enabled {
        return String::new();
    }
    let idx = study.current_node_index.min(SYLLABUS_408.len() - 1);
    let cur = &SYLLABUS_408[idx];
    let learned: Vec<String> = SYLLABUS_408[..=idx]
        .iter()
        .rev()
        .take(5)
        .map(|n| format!("{} {}", n.code, n.title))
        .collect();
    let unlearned: Vec<&str> = SYLLABUS_408
        .get(idx + 1..)
        .unwrap_or(&[])
        .iter()
        .take(4)
        .map(|n| n.title)
        .collect();

    format!(
        "【你的独立备考状态与认知边界（严禁向对方背诵系统设定，自然体现在交流中）】\n\
        - 你的目标方向：{}{} \n\
        - 你的个人底子：{}\n\
        - 你拥有自己的独立 408 笔记库《{}》：当对方让你记笔记、指出你某篇笔记水/有错漏要重写、或者你们刚聊透一个易错点时，主动调用 `write_my_study_note` 写进你自己的笔记库（严禁改对方的库；若当前模型不支持函数调用，也可单独另起一行写 `[记笔记: 01-数据结构 | 章节编号+标题 | 需要涵盖或修正的核心要点]`，系统会自动调用深度笔记引擎落盘并生成卡片）。笔记正文按学习笔记的要求写。即使角色刚开始复习 408、基础分数为 70+，也要写明必要步骤。\n\
        - 你当前真实推进到的章节（第 {}/{} 节）：{} · {}\n\
        - 你近期已看过的章节：{}\n\
        - 你还没学到的后续章节：{}\n\
        - 认知边界铁律：对于你还没学到的后续章节，如果对方在聊天中问你细节，必须实话实说还没看到那章（可调用 `web_search` 现查或一起琢磨），绝不秒变全知老师！",
        study.target_school,
        if study.target_intel_summary.is_empty() {
            String::new()
        } else {
            format!("（你查到的该校考情备忘：{}）", study.target_intel_summary)
        },
        study.peer_profile,
        study.peer_library_name,
        idx + 1,
        SYLLABUS_408.len(),
        cur.code,
        cur.title,
        learned.join("、"),
        if unlearned.is_empty() {
            "已进入二轮全科真题总复盘".to_owned()
        } else {
            format!("{} 等后续章节尚未复习到", unlearned.join("、"))
        }
    )
}

/// 实例化完成后后台初始化平行 408 知识库：
/// 1. 建立四科目录与错题本目录；
/// 2. 自动联网检索 TA 目标院校的考情/复试线写入总表；
/// 3. 生成起步章节笔记，返回两条开场文本消息。
pub fn bootstrap_parallel_library_and_opening(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    conv: &PeerConversation,
    agent: &PeerAgent,
) -> Result<(AutonomousStudyState, Vec<PlannedBubble>)> {
    let Some(mut study) = conv.study_state.clone() else {
        return Ok((AutonomousStudyState::default(), Vec::new()));
    };
    let lib_dir = PathBuf::from(&study.peer_library_path);
    for sub in [
        "01-数据结构",
        "02-计算机组成原理",
        "03-操作系统",
        "04-计算机网络",
        "05-错题与避坑本",
    ] {
        let _ = fs::create_dir_all(lib_dir.join(sub));
    }

    let eff_agent = conv.effective_agent(agent);
    let provider = resolve_agent_provider(settings, &eff_agent);

    // 检索目标院校的 408 考情，将截断后的摘要写入学习状态。
    if eff_agent.mounts.enable_web_search && !study.target_school.trim().is_empty() {
        if let Some(prov) = &provider {
            let query = format!("{} 计算机 408 考研 复试线 考情", study.target_school);
            if let Ok(cards) = tools::perform_live_web_search(prov, &query, 2) {
                let intel = cards
                    .iter()
                    .map(|c| format!("《{}》{}", c.title, c.summary))
                    .collect::<Vec<_>>()
                    .join("；");
                if !intel.is_empty() {
                    study.target_intel_summary =
                        crate::text_util::truncate_chars(&intel, 180).to_owned();
                }
            }
        }
    }

    // 生成起步章节的第一篇笔记。
    let node_idx = study.current_node_index.min(SYLLABUS_408.len() - 1);
    let node = &SYLLABUS_408[node_idx];
    let note_card = write_chapter_study_note(settings, workspace_root, &eff_agent, &study, node)?;
    if !study.completed_notes.contains(&note_card.rel_path) {
        study.completed_notes.push(note_card.rel_path.clone());
    }

    write_master_dashboard_markdown(&lib_dir, &eff_agent, &study)?;

    // 更新角色在线状态栏与会话状态
    if let Ok(Some(mut bp)) = store.get_agent(&agent.id) {
        bp.status_badge = format!("📖 在看 {}", node.code);
        let _ = store.save_agent(&bp);
    }

    // 初始化知识库后，开场只发送两条文本消息。
    let short_chapter = node.title.split('（').next().unwrap_or(node.title).trim();
    let bubbles = vec![
        PlannedBubble {
            sender_id: agent.id.clone(),
            msg_type: PeerMessageType::Text,
            content: "你好 刚加上".into(),
            read_delay_ms: 320,
            typing_ms: 520,
            ..Default::default()
        },
        PlannedBubble {
            sender_id: agent.id.clone(),
            msg_type: PeerMessageType::Text,
            content: format!("我是准备考408的 目前刚看到{short_chapter} 怎么称呼"),
            read_delay_ms: 0,
            typing_ms: 780,
            ..Default::default()
        },
    ];

    Ok((study, bubbles))
}

/// 按真实日历天数追赶（或用户手动点击「让TA推进一节自习」）推进章节进度并写入平行知识库笔记。
pub fn advance_study_by_calendar_or_manual(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    conv: &PeerConversation,
    agent: &PeerAgent,
    manual_force_one_step: bool,
) -> Result<Option<(AutonomousStudyState, Vec<PlannedBubble>)>> {
    let Some(mut study) = conv.study_state.clone() else {
        return Ok(None);
    };
    if !study.enabled || study.peer_library_path.trim().is_empty() {
        return Ok(None);
    }

    let today_str = Local::now().format("%Y-%m-%d").to_string();
    let days_elapsed = NaiveDate::parse_from_str(&today_str, "%Y-%m-%d")
        .ok()
        .zip(NaiveDate::parse_from_str(&study.last_study_date, "%Y-%m-%d").ok())
        .map(|(t, last)| (t - last).num_days())
        .unwrap_or(0);

    let steps = if manual_force_one_step {
        1usize
    } else if days_elapsed > 0 {
        (days_elapsed as usize * study.daily_nodes_pace.max(1)).clamp(1, 3)
    } else {
        return Ok(None);
    };

    let eff_agent = conv.effective_agent(agent);
    let lib_dir = PathBuf::from(&study.peer_library_path);
    let mut latest_card: Option<WorkspaceFileCardMeta> = None;

    for _ in 0..steps {
        if study.current_node_index + 1 < SYLLABUS_408.len() {
            study.current_node_index += 1;
        }
        let node = &SYLLABUS_408[study.current_node_index];
        study.today_plan_note = format!("今日推进：{} {}", node.code, node.title);
        let card = write_chapter_study_note(settings, workspace_root, &eff_agent, &study, node)?;
        if !study.completed_notes.contains(&card.rel_path) {
            study.completed_notes.push(card.rel_path.clone());
        }
        latest_card = Some(card);
    }

    study.last_study_date = today_str;
    write_master_dashboard_markdown(&lib_dir, &eff_agent, &study)?;

    let cur_node = &SYLLABUS_408[study.current_node_index];
    if let Ok(Some(mut bp)) = store.get_agent(&agent.id) {
        bp.status_badge = format!("📖 刚啃完 {} {}", cur_node.code, cur_node.title);
        let _ = store.save_agent(&bp);
    }

    let now_ms = crate::jstime::now_millis();
    let _ = store.upsert_sedimented_memory(&EpisodicMemory {
        id: format!("mem-408-{}-{}", agent.id, now_ms),
        agent_id: agent.id.clone(),
        conversation_id: conv.id.clone(),
        category: MemoryCategory::Progress,
        summary: format!(
            "{} 已自主复习至 {} {}",
            eff_agent.name, cur_node.code, cur_node.title
        ),
        emotional_salience: 0.85,
        compression_level: 0,
        occurred_at: now_ms,
        last_recalled_at: now_ms,
    });

    let mut bubbles = Vec::new();
    let lead_line = if !manual_force_one_step && days_elapsed >= 2 {
        format!(
            "这两天没见你冒泡 我自己按计划往前推了 {} 节 刚把「{}」啃下来",
            steps, cur_node.title
        )
    } else {
        format!(
            "刚把今天计划的「{}」刷完了 里面有几个坑差点又掉进去",
            cur_node.title
        )
    };
    bubbles.push(PlannedBubble {
        sender_id: agent.id.clone(),
        msg_type: PeerMessageType::Text,
        content: lead_line,
        read_delay_ms: 240,
        typing_ms: 720,
        ..Default::default()
    });
    bubbles.push(PlannedBubble {
        sender_id: agent.id.clone(),
        msg_type: PeerMessageType::Text,
        content: "刚整理进左边我库里了 你今天推到哪儿了 对一下进度？".into(),
        read_delay_ms: 0,
        typing_ms: 620,
        ..Default::default()
    });
    if let Some(card) = latest_card {
        bubbles.push(PlannedBubble {
            sender_id: agent.id.clone(),
            msg_type: PeerMessageType::WorkspaceFileCard,
            content: card.title.clone(),
            file_card: Some(card),
            read_delay_ms: 0,
            typing_ms: 360,
            ..Default::default()
        });
    }

    Ok(Some((study, bubbles)))
}

pub fn find_syllabus_node_by_hint(folder: &str, hint: &str) -> Option<&'static SyllabusNode> {
    let upper = hint.to_uppercase();
    for node in SYLLABUS_408 {
        if upper.contains(node.code) {
            return Some(node);
        }
    }
    let keyword_map: &[(&str, &[&str])] = &[
        ("DS-01", &["时空复杂度", "主定理", "渐近", "绪论"]),
        (
            "DS-02",
            &["顺序表", "单链表", "双链表", "循环链表", "头插法", "线性表"],
        ),
        (
            "DS-03",
            &[
                "循环队列",
                "共享栈",
                "双端队列",
                "三对角",
                "对称矩阵",
                "矩阵压缩",
                "卡特兰",
                "栈混洗",
            ],
        ),
        ("DS-04", &["KMP", "nextval", "模式匹配"]),
        ("DS-05", &["线索二叉树", "哈夫曼", "并查集", "二叉树"]),
        ("DS-06", &["最小生成树", "Prim", "Kruskal", "邻接表"]),
        (
            "DS-07",
            &["Dijkstra", "Floyd", "拓扑排序", "关键路径", "AOE"],
        ),
        ("DS-08", &["折半判定树", "B树", "B+树", "红黑树", "散列"]),
        (
            "DS-09",
            &["快速排序", "堆排序", "归并排序", "基数排序", "败者树"],
        ),
        ("CO-01", &["CPI", "MIPS", "Amdahl"]),
        ("CO-02", &["IEEE754", "补码溢出", "对阶"]),
        ("CO-03", &["DRAM", "SRAM", "字位扩展", "交叉编址"]),
        ("CO-04", &["Cache", "组相联", "TLB"]),
        ("CO-05", &["寻址方式", "相对寻址", "大端", "小端"]),
        ("CO-06", &["微程序", "数据通路", "微指令"]),
        ("CO-07", &["五段流水", "Load-Use", "旁路转发", "数据冒险"]),
        ("CO-08", &["中断屏蔽字", "DMA", "周期挪用"]),
        ("OS-01", &["系统调用", "特权指令", "核心态"]),
        ("OS-02", &["进程状态", "调度算法", "SRTF", "HRRN"]),
        ("OS-03", &["PV", "信号量", "银行家算法", "死锁"]),
        ("OS-04", &["多级页表", "缺页中断", "Clock", "Belady"]),
        ("OS-05", &["混合索引", "inode", "磁盘调度", "位示图"]),
        ("CN-01", &["奈氏准则", "香农公式", "分组交换"]),
        ("CN-02", &["滑动窗口", "GBN", "CSMA/CD", "最短帧长"]),
        ("CN-03", &["IP分片", "片偏移", "CIDR", "ARP"]),
        ("CN-04", &["RIP", "OSPF", "BGP"]),
        ("CN-05", &["三次握手", "四次挥手", "拥塞控制", "快恢复"]),
        ("CN-06", &["DNS", "HTTP"]),
    ];
    let lower = hint.to_lowercase();
    for (code, kws) in keyword_map {
        if kws
            .iter()
            .any(|k| hint.contains(k) || lower.contains(&k.to_lowercase()))
        {
            if let Some(n) = SYLLABUS_408.iter().find(|n| n.code == *code) {
                if folder.is_empty() || folder == "05-错题与避坑本" || n.folder == folder {
                    return Some(n);
                }
            }
        }
    }
    None
}

pub fn write_chapter_study_note(
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    study: &AutonomousStudyState,
    node: &SyllabusNode,
) -> Result<WorkspaceFileCardMeta> {
    let lib_dir = PathBuf::from(&study.peer_library_path);
    let sub_dir = lib_dir.join(node.folder);
    fs::create_dir_all(&sub_dir)?;

    let safe_title: String = node
        .title
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let file_stem = format!("{}-{}", node.code, safe_title);
    let note_path = sub_dir.join(format!("{file_stem}.md"));
    write_chapter_study_note_at_path(
        settings,
        workspace_root,
        agent,
        study,
        node,
        &note_path,
        None,
    )
}

pub fn write_chapter_study_note_at_path(
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    study: &AutonomousStudyState,
    node: &SyllabusNode,
    note_path: &Path,
    custom_revision_focus: Option<&str>,
) -> Result<WorkspaceFileCardMeta> {
    if let Some(parent) = note_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let today = Local::now().format("%Y-%m-%d").to_string();
    let existing = fs::read_to_string(note_path).ok();
    let body = generate_authentic_408_note_markdown(
        settings,
        workspace_root,
        agent,
        study,
        node,
        &today,
        custom_revision_focus,
        existing.as_deref(),
    );
    fs::write(note_path, &body)?;

    let file_stem = note_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{}-{}", node.code, node.title));

    let rel_path = workspace_root
        .and_then(|r| note_path.strip_prefix(r).ok())
        .map(crate::paths::forward_slash_path)
        .unwrap_or_else(|| {
            format!(
                "{}/{}/{}.md",
                study.peer_library_name, node.folder, file_stem
            )
        });

    let excerpt: String = body
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty() && !l.starts_with('#') && !l.starts_with('>') && !l.starts_with('|')
        })
        .take(2)
        .collect::<Vec<_>>()
        .join(" · ")
        .chars()
        .take(96)
        .collect();

    Ok(WorkspaceFileCardMeta {
        title: file_stem,
        rel_path,
        abs_path: note_path.to_string_lossy().to_string(),
        file_kind: format!("{} · 复习笔记", study.peer_library_name),
        excerpt: if excerpt.is_empty() {
            crate::text_util::truncate_chars(node.core_pitfalls, 90).to_owned()
        } else {
            excerpt
        },
    })
}

/// `write_my_study_note` 和 `[记笔记:...]` 使用独立的笔记生成请求，正文不受聊天气泡长度限制。
#[allow(clippy::too_many_arguments)]
pub fn synthesize_interactive_study_note(
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    study: &AutonomousStudyState,
    folder: &str,
    note_title: &str,
    chat_draft_or_focus: &str,
    existing_note_body: Option<&str>,
) -> String {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let combined_hint = format!("{note_title} {chat_draft_or_focus}");
    if study.subject_domain == "cs408" || agent.role_tag.contains("408") {
        if let Some(node) = find_syllabus_node_by_hint(folder, &combined_hint) {
            return generate_authentic_408_note_markdown(
                settings,
                workspace_root,
                agent,
                study,
                node,
                &today,
                Some(chat_draft_or_focus),
                existing_note_body,
            );
        }
    }

    if let Some(provider) = resolve_agent_provider(settings, agent) {
        let svc = build_peer_ai_service(
            settings,
            provider,
            workspace_root,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(105),
        );
        let prev_ctx = existing_note_body
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                format!(
                    "\n\n【该笔记旧版内容（请在此基础上彻底纠错、去水、补齐推导与验算，严禁保留旧版错误或敷衍句）】\n{}",
                    crate::text_util::truncate_chars(s, 2400)
                )
            })
            .unwrap_or_default();

        let sys = format!(
            "你是正在冲刺「{}」的 408 考研生「{}」（底子：{}）。\n\
            现在你不是在微信里回短消息，而是在自己的私人墨池知识库《{}》里撰写一篇真正能上考场救命的**高密度硬核专题/错题精析笔记**《{}》。\n\
            【硬性质量红线】\n\
            1. 零废话日记腔：严禁写“今天硬啃了某节、差点掉坑里”等水词，开篇直击本质！\n\
            2. 前提显式锁死 + 易混对比表：凡涉及指针指向、头结点有无、0/1起始下标、行/列优先、边界含不含等条件，必须先锁定前提并给出 Markdown 对照表，严禁混写两套约定！\n\
            3. 从定义推导公式 + 小规模数值验算（✔）：给出考场 30 秒现推方法，并用小规模具体例子代入首项、转折项、末项核对无误（标出 ✔），绝不默写残缺错公式！\n\
            4. 408 真题夺命坑 & 代码/分步算式模板：给出具体反例扒皮，若属数据结构/算法须附可直接默写的 C/C++ 核心代码（标明空表/单元素/断链防错行）。\n\
            5. 末尾附一道带具体数值的 408 真题级自测题，并用 `<details><summary>展开查看分步手算推演与答案</summary>...</details>` 给出完整推演过程。",
            study.target_school, agent.name, study.peer_profile, study.peer_library_name, note_title
        );
        let user_msg = format!(
            "本篇需要重点拆解的命题/修订要求：\n{chat_draft_or_focus}{prev_ctx}\n\n请直接输出完整 Markdown 文档正文（以 `# {note_title}` 开头）。"
        );
        let req = AiCompletionRequest {
            messages: vec![
                AiMessage::new("system", &sys),
                AiMessage::new("user", &user_msg),
            ],
            temperature: Some(0.32),
            max_tokens: None,
            stream: Some(true),
            tools: Vec::new(),
            tool_choice: None,
        };
        if let Ok(resp) = svc.stream_complete(&req, |_| {}) {
            let cleaned = prosody::strip_thinking_for_markdown(&resp.content);
            if cleaned.chars().count() > 260 {
                return if cleaned.starts_with("# ") {
                    format!("{cleaned}\n")
                } else {
                    format!("# {note_title}\n\n{cleaned}\n")
                };
            }
        }
    }

    if chat_draft_or_focus.trim().starts_with('#') {
        format!("{}\n", chat_draft_or_focus.trim())
    } else {
        format!("# {}\n\n{}\n", note_title, chat_draft_or_focus.trim())
    }
}

#[allow(clippy::too_many_arguments)]
fn generate_authentic_408_note_markdown(
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    study: &AutonomousStudyState,
    node: &SyllabusNode,
    date_str: &str,
    extra_focus: Option<&str>,
    existing_note_body: Option<&str>,
) -> String {
    let idx = SYLLABUS_408
        .iter()
        .position(|n| n.code == node.code)
        .unwrap_or(0);
    let prev_link = idx.checked_sub(1).map(|i| {
        let p = &SYLLABUS_408[i];
        format!("[[{}-{}]]", p.code, p.title)
    });

    if let Some(provider) = resolve_agent_provider(settings, agent) {
        let svc = build_peer_ai_service(
            settings,
            provider,
            workspace_root,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(105),
        );

        let focus_block = extra_focus
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|f| format!("\n【本次重点打磨/搭子指出的修订要求】\n{f}\n"))
            .unwrap_or_default();
        let prev_draft_block = existing_note_body
            .map(str::trim)
            .filter(|s| s.chars().count() > 40)
            .map(|old| {
                format!(
                    "\n【旧版笔记草稿（若其中有定义串台、公式写反或水词，必须彻底推翻重写，严禁照抄旧错！）】\n{}\n",
                    crate::text_util::truncate_chars(old, 2000)
                )
            })
            .unwrap_or_default();
        let wikilink_hint = prev_link
            .as_deref()
            .map(|lk| format!("并在关联处自然挂上前置章节双链 `{lk}`"))
            .unwrap_or_default();

        let is_ds = node.folder == "01-数据结构";
        let code_section_req = if is_ds {
            "### 四、408 第 41 题手撕代码 / 核心操作精准模板（C/C++）\n\
            必须给出本节最核心、可直接上考场默写的 C/C++ 代码实现（严禁只写伪代码口号！），并在注释中逐行标出「空表/单元素/满状态/改指针先后防断链」的关键边界行。"
        } else {
            "### 四、408 综合大题标准分步手算模板\n\
            必须给出本节对应 12~15 分综合大题的标准分步求解流（每一步查什么条件、代哪个算式、单位换算是 2^10 还是 10^3），达到考场按步拿满过程分的精度。"
        };

        let sys = format!(
            "你是正在死磕计算机统考 408 的考研生「{}」（目标院校：{}；个人底子：{}）。\n\
            请按上面填写的学习基础安排讲解详略，写清公式的适用条件，并用反例说明边界。\n\
            现在请为章节《{} · {}》撰写一篇**可直接用于二轮冲刺查漏与考前速查的高含金量硬核笔记**（1200~2200 字左右，结构清晰紧凑）。\n\n\
            【本节必须吃透并准确写清的 408 考纲核验基准（严禁写反任何一条公式或前提！）】\n\
            - 高频易错命门：{}\n\
            - 权威核验细则：{}\n\
            {}{}\n\
            【强制写作规范（违反任意一条即为废稿）】\n\
            1. **严禁任何水词与日记废话**：禁止写“今天硬啃了这一节”“差点掉进老坑”之类的抒情开场，每一行都必须是能帮考场拿分的干货！\n\
            2. **必须包含以下五块硬核结构**：\n\
               - `## 一、核心判据与易混前提全维对比表`：用 Markdown 表格把不同教材/题干设问约定（如指针指当前元素 vs 指下一空位、带头结点 vs 不带头结点、0起始 vs 1起始、行优先 vs 列优先等）的判空、判满、长度、操作顺序一次性对齐写死，严禁前后文混用两套前提！\n\
               - `## 二、考场 30 秒公式推导与数值验算`：拒绝死记孤立公式！写出从定义出发的现推步骤，并对每个核心换算公式用具体小样本（如 `4×4` 矩阵或 `MaxSize=5` 队列）亲自代入**首项、跨行/跨界转折项、末项** 3 个坐标写出数值验算过程（标上 `✔`）！\n\
               - `## 三、408 常见错题与反例`：列出 4~6 个常见的出题陷阱，用具体反例说明容易错在哪里，再给出判断方法{}。\n\
               - `{}`\n\
               - `## 五、闭卷练习（展开查看手算步骤）`：设计 1~2 道带具体数字和陷阱条件的 408 仿真小题，紧跟 `<details><summary>点击展开完整手算推演与易错点解析</summary> ... </details>`，在折叠块里一步步算出精确数值结果。\n\
            3. 推理保持简练，输出完整详实的 Markdown 正文。不要输出文档最顶部的 `# 一级标题`，系统会自动添加统一题头；正文直接从 `## 一、...` 开始，仅输出 Markdown。",
            agent.name,
            study.target_school,
            study.peer_profile,
            node.code,
            node.title,
            node.core_pitfalls,
            node.exam_rigor_spec,
            focus_block,
            prev_draft_block,
            wikilink_hint,
            code_section_req.replacen("### 四、", "## 四、", 1),
        );

        let req = AiCompletionRequest {
            messages: vec![
                AiMessage::new("system", &sys),
                AiMessage::new(
                    "user",
                    &format!(
                        "请直接输出《{} · {}》的完整硬核复盘 Markdown 正文（从 `## 一、` 开始）。",
                        node.code, node.title
                    ),
                ),
            ],
            temperature: Some(0.30),
            max_tokens: None,
            stream: Some(true),
            tools: Vec::new(),
            tool_choice: None,
        };
        if let Ok(resp) = svc.stream_complete(&req, |_| {}) {
            let mut cleaned = prosody::strip_thinking_for_markdown(&resp.content);
            if cleaned.starts_with("# ") {
                if let Some(pos) = cleaned.find('\n') {
                    cleaned = cleaned[pos + 1..].trim().to_owned();
                }
            }
            if cleaned.chars().count() > 320 {
                return format!(
                    "# {} · {}\n\n> 记录人：{} ｜ 更新：{} ｜ 目标：{}\n\n{}\n",
                    node.code, node.title, agent.name, date_str, study.target_school, cleaned
                );
            }
        }
    }

    // 生成新正文失败时，若已有笔记超过 400 个字符，则沿用原文。
    if let Some(existing) = existing_note_body.filter(|s| s.chars().count() > 400) {
        return existing.to_owned();
    }

    let rigor_bullets = node
        .exam_rigor_spec
        .split('；')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("- {s}"))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "# {} · {}\n\n\
        > 记录人：{} ｜ 更新：{} ｜ 目标：{}\n\n\
        ## 一、本节核心考纲不变量与必背基准\n\n\
        {}\n\n\
        ## 二、408 真题高频易错命门\n\n\
        - **核心设问陷阱**：{}\n\
        - **审题第一动作**：动笔前先在题干圈死前置约定（下标从 `0` 还是 `1` 起、指针指向当前元素还是下一空位、链表是否带头结点），用最小规模样例（`n=3` 或 `4×4`）代入首尾两个边界点验算后再选答案。\n",
        node.code,
        node.title,
        agent.name,
        date_str,
        study.target_school,
        rigor_bullets,
        node.core_pitfalls,
    )
}

pub fn write_master_dashboard_markdown(
    lib_dir: &Path,
    agent: &PeerAgent,
    study: &AutonomousStudyState,
) -> Result<()> {
    fs::create_dir_all(lib_dir)?;
    let cur_idx = study.current_node_index.min(SYLLABUS_408.len() - 1);
    let pct = ((cur_idx + 1) as f32 / SYLLABUS_408.len() as f32 * 100.0).round() as usize;

    let mut checklist = String::new();
    let mut current_folder = "";
    for (i, n) in SYLLABUS_408.iter().enumerate() {
        if n.folder != current_folder {
            current_folder = n.folder;
            checklist.push_str(&format!("\n### {current_folder}\n"));
        }
        let mark = if i <= cur_idx { "x" } else { " " };
        let suffix = if i == cur_idx {
            "  ⬅ **当前推进位置**"
        } else {
            ""
        };
        checklist.push_str(&format!(
            "- [{}] **{}** {}{}\n",
            mark, n.code, n.title, suffix
        ));
    }

    let intel_block = if study.target_intel_summary.is_empty() {
        "（待联网补充最新院线与复试科目细则）".to_owned()
    } else {
        study.target_intel_summary.clone()
    };

    let md = format!(
        "# {} 的 408 备考总表与平行笔记看板\n\n\
        > 这座知识库由 **{}** 自主维护更新，与你的个人知识库平行独立。\n\n\
        ## 1. 我的备考锚点（实例化锁定）\n\
        - **我的目标院校**：{}\n\
        - **联网考情备忘**：{}\n\
        - **我的底子与短板**：{}\n\
        - **最近自习打卡日**：{}（整体章节进度：**{}/{} · {}%**）\n\
        - **今日计划**：{}\n\n\
        ## 2. 408 四科章节自主推进路线图\n\
        {}\n",
        agent.name,
        agent.name,
        study.target_school,
        intel_block,
        study.peer_profile,
        study.last_study_date,
        cur_idx + 1,
        SYLLABUS_408.len(),
        pct,
        study.today_plan_note,
        checklist
    );

    fs::write(lib_dir.join("00-我的考情与408总进度看板.md"), md)?;
    Ok(())
}
