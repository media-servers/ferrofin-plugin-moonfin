pub fn render_config_page(plugin_id: &str, plugin_name: &str) -> String {
    format!(
        r#"<div id="moonfinConfigPage" data-role="page" class="page type-interior pluginConfigurationPage">
  <div data-role="content">
    <div class="content-primary">
      <form id="moonfinConfigForm">
        <div class="sectionTitleContainer flex align-items-center">
          <h2 class="sectionTitle">{plugin_name} (Moonbase) Settings</h2>
        </div>

        <div class="verticalSection">
          <h3>Feature Toggles</h3>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enableSettingsSync" /><span>Enable Settings Sync</span></label>
            <div class="fieldDescription">Sync per-user Moonfin preferences across devices (global, mobile, desktop, tv).</div>
          </div>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enableSeerr" /><span>Enable Seerr Proxy</span></label>
            <div class="fieldDescription">Proxy Seerr / Jellyseerr / Overseerr requests through Ferrofin with server-side credentials.</div>
          </div>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enableMdbList" /><span>Enable MDBList</span></label>
            <div class="fieldDescription">Provide MDBList ratings and Watching Now feeds.</div>
          </div>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enableTmdb" /><span>Enable TMDB</span></label>
            <div class="fieldDescription">Provide TMDB details, studio logos, episode/season ratings, reviews, and discovery rows.</div>
          </div>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enablePinProtection" /><span>Enable PIN Protection</span></label>
            <div class="fieldDescription">Allow users to protect their profile with a 4-digit server-verified PIN.</div>
          </div>
          <div class="checkboxContainer checkboxContainer-withDescription">
            <label><input is="emby-checkbox" type="checkbox" id="enableServerMessages" /><span>Enable Server Messages</span></label>
            <div class="fieldDescription">Serve admin announcements and broadcast notices to Moonfin clients.</div>
          </div>
        </div>

        <div class="verticalSection">
          <h3>External Service Credentials (Server-Side Only)</h3>
          <div class="selectContainer">
            <label class="selectLabel" for="requestProvider">Request Provider</label>
            <select is="emby-select" id="requestProvider">
              <option value="seerr">Seerr / Jellyseerr / Overseerr</option>
              <option value="holyarrs">HolyArrs (Radarr + Sonarr Bridge)</option>
            </select>
            <div class="fieldDescription">Choose between a Seerr instance or HolyArrs (translated to Seerr API v1 by this plugin).</div>
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="seerrUrl">Seerr URL</label>
            <input is="emby-input" id="seerrUrl" type="text" placeholder="https://seerr.example.com" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="seerrDisplayName">Request Provider Display Name</label>
            <input is="emby-input" id="seerrDisplayName" type="text" placeholder="Seerr" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="seerrApiKey">Seerr API Key</label>
            <input is="emby-input" id="seerrApiKey" type="password" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="holyarrsUrl">HolyArrs URL</label>
            <input is="emby-input" id="holyarrsUrl" type="text" placeholder="http://localhost:6262" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="holyarrsRadarrKey">HolyArrs Radarr API Key (Movies)</label>
            <input is="emby-input" id="holyarrsRadarrKey" type="password" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="holyarrsSonarrKey">HolyArrs Sonarr API Key (Shows)</label>
            <input is="emby-input" id="holyarrsSonarrKey" type="password" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="defaultRadarrProfileId">Default Radarr Quality Profile ID (Optional)</label>
            <input is="emby-input" id="defaultRadarrProfileId" type="number" placeholder="Auto-select first" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="defaultRadarrRootFolder">Default Radarr Root Folder (Optional)</label>
            <input is="emby-input" id="defaultRadarrRootFolder" type="text" placeholder="Auto-select first" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="defaultSonarrProfileId">Default Sonarr Quality Profile ID (Optional)</label>
            <input is="emby-input" id="defaultSonarrProfileId" type="number" placeholder="Auto-select first" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="defaultSonarrRootFolder">Default Sonarr Root Folder (Optional)</label>
            <input is="emby-input" id="defaultSonarrRootFolder" type="text" placeholder="Auto-select first" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="mdblistApiKey">MDBList API Key</label>
            <input is="emby-input" id="mdblistApiKey" type="password" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="tmdbApiKey">TMDB API Key / Read Access Token</label>
            <input is="emby-input" id="tmdbApiKey" type="password" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="ferrofinLocalUrl">Ferrofin Local URL (Optional Token Fallback)</label>
            <input is="emby-input" id="ferrofinLocalUrl" type="text" placeholder="http://127.0.0.1:8096" />
          </div>
        </div>

        <div class="verticalSection">
          <h3>Server Broadcast Notice</h3>
          <div class="checkboxContainer">
            <label><input is="emby-checkbox" type="checkbox" id="broadcastEnabled" /><span>Show Broadcast Message</span></label>
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="broadcastTitle">Title</label>
            <input is="emby-input" id="broadcastTitle" type="text" />
          </div>
          <div class="inputContainer">
            <label class="inputLabel" for="broadcastBody">Body</label>
            <textarea is="emby-textarea" id="broadcastBody" rows="3" class="emby-textarea"></textarea>
          </div>
        </div>

        <div class="verticalSection">
          <h3>Default User Settings (JSON)</h3>
          <div class="inputContainer">
            <textarea is="emby-textarea" id="defaultUserSettings" rows="6" class="emby-textarea" style="font-family:monospace;"></textarea>
          </div>
        </div>

        <button is="emby-button" type="submit" class="raised button-submit block"><span>Save</span></button>
      </form>
    </div>
  </div>
  <script type="text/javascript">
  (function () {{
    var pluginId = '{plugin_id}';
    var page = document.querySelector('#moonfinConfigPage');

    function val(id) {{ return page.querySelector('#' + id); }}

    page.addEventListener('pageshow', function () {{
      Dashboard.showLoadingMsg();
      ApiClient.getPluginConfiguration(pluginId).then(function (cfg) {{
        val('enableSettingsSync').checked = cfg.enableSettingsSync !== false;
        val('enableSeerr').checked = !!cfg.enableSeerr;
        val('enableMdbList').checked = cfg.enableMdbList !== false;
        val('enableTmdb').checked = cfg.enableTmdb !== false;
        val('enablePinProtection').checked = cfg.enablePinProtection !== false;
        val('enableServerMessages').checked = cfg.enableServerMessages !== false;
        val('requestProvider').value = cfg.requestProvider || 'seerr';
        val('seerrUrl').value = cfg.seerrUrl || '';
        val('seerrDisplayName').value = cfg.seerrDisplayName || 'Seerr';
        val('seerrApiKey').value = cfg.seerrApiKey || '';
        val('holyarrsUrl').value = cfg.holyarrsUrl || '';
        val('holyarrsRadarrKey').value = cfg.holyarrsRadarrKey || '';
        val('holyarrsSonarrKey').value = cfg.holyarrsSonarrKey || '';
        val('defaultRadarrProfileId').value = cfg.defaultRadarrProfileId != null ? String(cfg.defaultRadarrProfileId) : '';
        val('defaultRadarrRootFolder').value = cfg.defaultRadarrRootFolder || '';
        val('defaultSonarrProfileId').value = cfg.defaultSonarrProfileId != null ? String(cfg.defaultSonarrProfileId) : '';
        val('defaultSonarrRootFolder').value = cfg.defaultSonarrRootFolder || '';
        val('mdblistApiKey').value = cfg.mdblistApiKey || '';
        val('tmdbApiKey').value = cfg.tmdbApiKey || '';
        val('ferrofinLocalUrl').value = cfg.ferrofinLocalUrl || '';
        var bc = cfg.broadcastMessage || {{}};
        val('broadcastEnabled').checked = !!bc.enabled;
        val('broadcastTitle').value = bc.title || '';
        val('broadcastBody').value = bc.body || '';
        val('defaultUserSettings').value = JSON.stringify(cfg.defaultUserSettings || {{}}, null, 2);
        Dashboard.hideLoadingMsg();
      }}).catch(Dashboard.processErrorResponse);
    }});

    page.querySelector('#moonfinConfigForm').addEventListener('submit', function (e) {{
      e.preventDefault();
      var defaults = {{}};
      try {{
        var raw = val('defaultUserSettings').value.trim();
        defaults = raw ? JSON.parse(raw) : {{}};
      }} catch (err) {{
        Dashboard.alert('Invalid JSON in Default User Settings: ' + err.message);
        return false;
      }}
      Dashboard.showLoadingMsg();
      ApiClient.getPluginConfiguration(pluginId).then(function (cfg) {{
        cfg.enableSettingsSync = val('enableSettingsSync').checked;
        cfg.enableSeerr = val('enableSeerr').checked;
        cfg.enableMdbList = val('enableMdbList').checked;
        cfg.enableTmdb = val('enableTmdb').checked;
        cfg.enablePinProtection = val('enablePinProtection').checked;
        cfg.enableServerMessages = val('enableServerMessages').checked;
        cfg.requestProvider = val('requestProvider').value || 'seerr';
        cfg.seerrUrl = val('seerrUrl').value.trim();
        cfg.seerrDisplayName = val('seerrDisplayName').value.trim() || 'Seerr';
        cfg.seerrApiKey = val('seerrApiKey').value.trim();
        cfg.holyarrsUrl = val('holyarrsUrl').value.trim();
        cfg.holyarrsRadarrKey = val('holyarrsRadarrKey').value.trim();
        cfg.holyarrsSonarrKey = val('holyarrsSonarrKey').value.trim();
        var rProf = val('defaultRadarrProfileId').value.trim();
        cfg.defaultRadarrProfileId = rProf ? parseInt(rProf, 10) : null;
        cfg.defaultRadarrRootFolder = val('defaultRadarrRootFolder').value.trim();
        var sProf = val('defaultSonarrProfileId').value.trim();
        cfg.defaultSonarrProfileId = sProf ? parseInt(sProf, 10) : null;
        cfg.defaultSonarrRootFolder = val('defaultSonarrRootFolder').value.trim();
        cfg.mdblistApiKey = val('mdblistApiKey').value.trim();
        cfg.tmdbApiKey = val('tmdbApiKey').value.trim();
        cfg.ferrofinLocalUrl = val('ferrofinLocalUrl').value.trim();
        cfg.broadcastMessage = {{
          enabled: val('broadcastEnabled').checked,
          id: 'config-broadcast',
          title: val('broadcastTitle').value.trim(),
          body: val('broadcastBody').value.trim(),
          color: 'blue',
          delivery: 'inbox',
          audience: 'all'
        }};
        cfg.defaultUserSettings = defaults;
        ApiClient.updatePluginConfiguration(pluginId, cfg).then(
          Dashboard.processPluginConfigurationUpdateResult
        ).catch(Dashboard.processErrorResponse);
      }}).catch(Dashboard.processErrorResponse);
      return false;
    }});
  }})();
  </script>
</div>
"#
    )
}
