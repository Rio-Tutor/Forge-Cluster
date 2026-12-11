package com.riotutor.forge

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Router
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

private val ForgeBackground = Color(0xFF0B1016)
private val ForgePanel = Color(0xFF151E28)
private val ForgeCyan = Color(0xFF42D7E8)
private val ForgeGreen = Color(0xFF70D6A2)
private val ForgeMuted = Color(0xFF91A2B5)

data class WorkerCard(
    val name: String,
    val address: String,
    val cpu: String,
    val gpu: String,
    val ram: String,
    val benchmark: String
)
data class ClusterSnapshot(val status: String, val workerCount: Int, val workers: List<WorkerCard>)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(
                primary = ForgeCyan, secondary = ForgeGreen,
                background = ForgeBackground, surface = ForgePanel,
                onBackground = Color.White, onSurface = Color.White
            )) { ForgeApp() }
        }
    }
}

@Composable
private fun ForgeApp() {
    var apiAddress by remember { mutableStateOf("http://") }
    var apiToken by remember { mutableStateOf("") }
    var snapshot by remember { mutableStateOf<ClusterSnapshot?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun refresh() {
        scope.launch {
            loading = true
            error = null
            try {
                snapshot = fetchCluster(apiAddress.trim().trimEnd('/'), apiToken)
            } catch (failure: Exception) {
                error = failure.message ?: "Unable to connect to FORGE master"
                snapshot = null
            } finally { loading = false }
        }
    }

    Surface(Modifier.fillMaxSize(), color = ForgeBackground) {
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Column {
                    Text("FORGE", fontSize = 30.sp, fontWeight = FontWeight.Black, color = Color.White)
                    Text("DISTRIBUTED COMPUTE", fontSize = 10.sp, color = ForgeCyan, letterSpacing = 2.sp)
                }
                Surface(shape = RoundedCornerShape(12.dp), color = ForgePanel) {
                    Text("MOBILE / 0.1", Modifier.padding(12.dp), color = ForgeMuted, fontSize = 11.sp)
                }
            }

            Card(colors = CardDefaults.cardColors(containerColor = ForgePanel)) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("MASTER CONNECTION", color = ForgeCyan, fontSize = 11.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.5.sp)
                    OutlinedTextField(
                        value = apiAddress, onValueChange = { apiAddress = it },
                        modifier = Modifier.fillMaxWidth(), singleLine = true,
                        label = { Text("Master API address") },
                        placeholder = { Text("http://192.168.1.x:7880") }
                    )
                    OutlinedTextField(
                        value = apiToken, onValueChange = { apiToken = it },
                        modifier = Modifier.fillMaxWidth(), singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        label = { Text("API bearer token") }
                    )
                    Button(onClick = { refresh() }, enabled = !loading && apiAddress.startsWith("http"), modifier = Modifier.fillMaxWidth()) {
                        if (loading) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                        else {
                            Icon(Icons.Filled.Router, contentDescription = null)
                            Text("  Connect to cluster")
                        }
                    }
                    Text("Use the master's private-LAN address. The API token stays in memory for this session.", color = ForgeMuted, fontSize = 11.sp)
                }
            }

            error?.let {
                Card(colors = CardDefaults.cardColors(containerColor = Color(0xFF3A2025))) {
                    Text(it, Modifier.padding(14.dp), color = Color(0xFFFFB7B7))
                }
            }

            snapshot?.let { data ->
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    Text("CLUSTER OVERVIEW", color = ForgeCyan, fontWeight = FontWeight.Bold, fontSize = 12.sp, letterSpacing = 1.4.sp)
                    Button(onClick = { refresh() }, enabled = !loading) {
                        Icon(Icons.Filled.Refresh, contentDescription = "Refresh")
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    MetricCard("MASTER", data.status.uppercase(), Modifier.weight(1f), ForgeGreen)
                    MetricCard("WORKERS", data.workerCount.toString(), Modifier.weight(1f), ForgeCyan)
                }
                Text("REGISTERED NODES", color = ForgeCyan, fontWeight = FontWeight.Bold, fontSize = 12.sp, letterSpacing = 1.4.sp)
                if (data.workers.isEmpty()) Text("No workers registered yet.", color = ForgeMuted)
                else data.workers.forEach { WorkerPanel(it) }
            }

            Spacer(Modifier.height(12.dp))
            HorizontalDivider(color = ForgePanel)
            Text("FORGE • LOCAL CLUSTER CONTROL", color = ForgeMuted, fontSize = 10.sp, letterSpacing = 1.sp)
        }
    }
}

@Composable
private fun MetricCard(label: String, value: String, modifier: Modifier, accent: Color) {
    Card(modifier, colors = CardDefaults.cardColors(containerColor = ForgePanel)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(label, color = ForgeMuted, fontSize = 10.sp, letterSpacing = 1.2.sp)
            Text(value, color = accent, fontSize = 23.sp, fontWeight = FontWeight.Bold)
        }
    }
}

@Composable
private fun WorkerPanel(worker: WorkerCard) {
    Card(colors = CardDefaults.cardColors(containerColor = ForgePanel)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Memory, contentDescription = null, tint = ForgeCyan)
                Text(worker.name, Modifier.padding(start = 8.dp), fontWeight = FontWeight.SemiBold)
            }
            Text(worker.address, color = ForgeMuted, fontSize = 12.sp)
            HorizontalDivider(color = Color(0xFF293746))
            Text("CPU   " + worker.cpu, fontSize = 12.sp)
            Text("GPU   " + worker.gpu, fontSize = 12.sp)
            Text("RAM   " + worker.ram, fontSize = 12.sp)
            Text("CPU benchmark   " + worker.benchmark, color = ForgeGreen, fontSize = 12.sp)
        }
    }
}

private suspend fun fetchCluster(baseUrl: String, token: String): ClusterSnapshot = withContext(Dispatchers.IO) {
    require(baseUrl.startsWith("http://") || baseUrl.startsWith("https://")) { "Enter a valid master API URL." }

    fun get(path: String): String {
        val connection = URL(baseUrl + path).openConnection() as HttpURLConnection
        try {
            connection.requestMethod = "GET"
            connection.connectTimeout = 5_000
            connection.readTimeout = 5_000
            connection.setRequestProperty("Accept", "application/json")
            if (token.isNotBlank()) connection.setRequestProperty("Authorization", "Bearer " + token)
            val status = connection.responseCode
            val stream = if (status in 200..299) connection.inputStream else connection.errorStream
            val body = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (status !in 200..299) {
                val message = runCatching { JSONObject(body).optString("error") }.getOrNull()
                throw IllegalStateException(message?.takeIf { it.isNotBlank() } ?: "Master returned HTTP " + status)
            }
            return body
        } finally { connection.disconnect() }
    }

    val health = JSONObject(get("/api/health"))
    val workerArray = JSONArray(get("/api/workers"))
    val workers = buildList {
        for (index in 0 until workerArray.length()) {
            val worker = workerArray.getJSONObject(index)
            val hardware = worker.optJSONObject("hardware") ?: JSONObject()
            val ramMb = hardware.optLong("total_ram_mb", 0L)
            add(WorkerCard(
                name = worker.optString("worker_name", "Unnamed worker"),
                address = worker.optString("task_address", "Address unavailable"),
                cpu = hardware.optString("cpu_model", "Not detected").ifBlank { "Not detected" },
                gpu = hardware.optString("gpu_model", "Not detected").ifBlank { "Not detected" },
                ram = if (ramMb > 0) "%.1f GB".format(ramMb / 1024.0) else "Not detected",
                benchmark = worker.optLong("benchmark_score", 0L).toString() + " iterations/sec"
            ))
        }
    }
    ClusterSnapshot(
        status = health.optString("status", "unknown"),
        workerCount = health.optInt("registered_workers", workers.size),
        workers = workers
    )
}
